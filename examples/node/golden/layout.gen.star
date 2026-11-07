# layout.gen.star - written by `pcbc place` for node: the placement. BUILD OUTPUT.
# Never edit it, and never read it as design input: it is rewritten on every run.
# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines
# pasted there places the board the same. A '# auto' line is the generator's draft.
# The lines after '# The board' are the placed board, one KiCad primitive per line: layout.kicad_pcb is
# written from them. They are build output, never locks.
# airwire 339.276 mm: an engine objective (a tie-breaker), never an enforced number. Objective: pcbc physics objective (every load its own decap, the decoupling-loop and stated budgets by closed-form inductance on the placement model, net spans, octile length bounds; airwire a tie-breaker)
Outline(at=(0, -7.25), width=30.05, height=30.6)  # derived: left keepout ANTENNA, right edge J_LOAD, top free (provisional), bottom edge J1
Keepout("ANTENNA", box=(0, 0, 6.4, 15), no=["tracks", "vias", "pads", "copperpour"], layers="all", edge="left")  # core
Place("U1", left=1, top=1, rotate=90)  # core; at=(12, 7.6), rotate=90
Place("J1", edge="bottom", left=4.43, rotate=0)  # core edge; at=(8.9, 18.25), rotate=0
Place("U4", at=(15.65, 16.9), rotate=0)  # auto: draft
Place("U3", at=(2.2, 16.7), rotate=0)  # auto: draft
Place("U2", at=(15.85, 20.5), rotate=270)  # auto: draft
Place("U5", at=(19.5, 13), rotate=90)  # auto: draft
Place("Q1", at=(22.8, 1.7), rotate=0)  # auto: draft
Place("C_3V3", at=(18.85, 16.7), rotate=270)  # auto: draft
Place("C_3V3_HF", at=(20.95, 15.45), rotate=0)  # auto: draft
Place("C_BME", at=(18.3, 20.05), rotate=270)  # auto: draft
Place("C_EN", at=(18.75, 10.55), rotate=0)  # auto: draft
Place("C_MCU", at=(2.4, 19.55), rotate=180)  # auto: draft
Place("C_MCU_HF", at=(21.75, 13.8), rotate=90)  # auto: draft
Place("C_OPA", at=(22.15, 12.35), rotate=0)  # auto: draft
Place("C_VBUS", at=(19.3, 21.7), rotate=0)  # auto: draft
Place("C_VBUS_HF", at=(15.05, 22.65), rotate=0)  # auto: draft
Place("D1", at=(27.65, 1.5), rotate=0)  # auto: draft
Place("J_LOAD", edge="right", top=8.05, rotate=270)  # core edge; at=(26.65, 11.75), rotate=270
Place("R_BOOT", at=(18.35, 4.1), rotate=90)  # auto: draft
Place("R_CC1", at=(3.35, 21.25), rotate=270)  # auto: draft
Place("R_CC2", at=(22.4, 16.3), rotate=270)  # auto: draft
Place("R_EN", at=(20.6, 10.5), rotate=180)  # auto: draft
Place("R_G", at=(18.35, 9.1), rotate=90)  # auto: draft
Place("R_LED", at=(19.85, 9.2), rotate=0)  # auto: draft
Place("R_NTC", at=(22.1, 10.1), rotate=270)  # auto: draft
Place("R_PD", at=(25.35, 3.55), rotate=0)  # auto: draft
Place("R_SCL", at=(18.35, 6.3), rotate=270)  # auto: draft
Place("R_SDA", at=(19.45, 7.1), rotate=270)  # auto: draft
Place("R_TDIV", at=(21.75, 8.6), rotate=180)  # auto: draft
Place("SW_BOOT", at=(19.45, 0.75), rotate=90)  # auto: draft
Place("SW_RST", at=(23.95, 6.2), rotate=0)  # auto: draft
Fiducial("FID1", at=(25.7, -2.9))  # auto
Fiducial("FID2", at=(25.7, 19))  # auto
Fiducial("FID3", at=(20.85, 19))  # auto
SilkPoly(pts=[(25.35, 1), (25.65, 1), (25.65, 2), (25.35, 2)])  # auto: the mark of D1 pad 2
SilkCircle(at=(23.75, 13.65), diameter=1)  # auto: the mark of J_LOAD pad 1
SilkCircle(at=(17.55, 15.5), diameter=0.4)  # auto: the mark of U4 pad 1
SilkCircle(at=(24.7, 1.95), diameter=0.65)  # auto: the mark of Q1 pad 1
SilkCircle(at=(7.8, 14.45), diameter=0.4)  # auto: the mark of U1 pad 1
SilkCircle(at=(13.95, 18.75), diameter=0.55)  # auto: the mark of U2 pad 1
SilkCircle(at=(21.15, 11.45), diameter=0.4)  # auto: the mark of U5 pad 1
# Ref("C_3V3"): not printed (place.ref_hidden)
# Ref("C_3V3_HF"): not printed (place.ref_hidden)
# Ref("C_BME"): not printed (place.ref_hidden)
# Ref("C_EN"): not printed (place.ref_hidden)
# Ref("C_MCU"): not printed (place.ref_hidden)
# Ref("C_MCU_HF"): not printed (place.ref_hidden)
# Ref("C_OPA"): not printed (place.ref_hidden)
Ref("C_VBUS", at=(23.4, 21.7), rotate=0)  # auto
# Ref("C_VBUS_HF"): not printed (place.ref_hidden)
Ref("D1", at=(27.65, -0.05), rotate=0)  # auto
# Ref("J1"): not printed (place.ref_hidden)
Ref("J_LOAD", at=(27.15, 16.35), rotate=0)  # auto
Ref("Q1", at=(21, 4), rotate=0)  # auto
# Ref("R_BOOT"): not printed (place.ref_hidden)
# Ref("R_CC1"): not printed (place.ref_hidden)
Ref("R_CC2", at=(23.65, 18.1), rotate=90)  # auto
# Ref("R_EN"): not printed (place.ref_hidden)
# Ref("R_G"): not printed (place.ref_hidden)
# Ref("R_LED"): not printed (place.ref_hidden)
# Ref("R_NTC"): not printed (place.ref_hidden)
Ref("R_PD", at=(27.95, 4.55), rotate=0)  # auto
# Ref("R_SCL"): not printed (place.ref_hidden)
# Ref("R_SDA"): not printed (place.ref_hidden)
# Ref("R_TDIV"): not printed (place.ref_hidden)
Ref("SW_BOOT", at=(14.55, -1.7), rotate=0)  # auto
# Ref("SW_RST"): not printed (place.ref_hidden)
Ref("U1", at=(13.45, 14.85), rotate=0)  # auto
# Ref("U2"): not printed (place.ref_hidden)
# Ref("U3"): not printed (place.ref_hidden)
# Ref("U4"): not printed (place.ref_hidden)
# Ref("U5"): not printed (place.ref_hidden)
# The board, primitive by primitive (what layout.kicad_pcb is written from):
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_PD", value="100k", at=(25.35, 3.55), angle=0, locked=False, uuid="0e81ea8f-767b-4462-8ce3-b0bdba607fb4", path="/8f1b25c5-f88e-4e8e-8dd9-1a8902fc9679", nets=[("1", "/GATE"), ("2", "GND")], ref_at=(27.95, 4.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_CC2", value="5.1k", at=(22.4, 16.3), angle=270, locked=False, uuid="15d34ddc-3f9d-410f-8b6e-7bc971609c67", path="/e287e7d7-b800-43cb-8897-f1227c429026", nets=[("1", "/CC2"), ("2", "GND")], ref_at=(23.65, 18.1), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_SDA", value="4.7k", at=(19.45, 7.1), angle=270, locked=False, uuid="24b208ec-a888-445b-8dc2-a29a207b2e8e", path="/4436cb3c-7b42-48c1-8533-d574be48f5b6", nets=[("1", "3V3"), ("2", "/SDA")], ref_at=(19.45, 7.1), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_MCU_HF", value="100nF", at=(21.75, 13.8), angle=90, locked=False, uuid="28e2fb80-47fa-4935-862b-d39a8c48b446", path="/1dbe5151-d31c-4f8b-81a5-94882fb831a9", nets=[("1", "3V3"), ("2", "GND")], ref_at=(21.75, 13.8), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_3V3", value="10uF", at=(18.85, 16.7), angle=270, locked=False, uuid="2a508294-428b-498e-8840-939f28aae64d", path="/a1954a62-852e-4c8b-8e93-b47a76620776", nets=[("1", "3V3"), ("2", "GND")], ref_at=(18.85, 16.7), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.14058, -0.51), (0.14058, -0.51))]), (1, 0.15, [((-0.14058, 0.51), (0.14058, 0.51))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_LED", value="1k", at=(19.85, 9.2), angle=0, locked=False, uuid="2d8a6533-7e68-49b8-8b51-c74b5ac1a4c6", path="/daf656fb-d9b1-4117-8391-a35ef275b3fd", nets=[("1", "/LED"), ("2", "/LED_A")], ref_at=(19.85, 9.2), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_VBUS", value="10uF", at=(19.3, 21.7), angle=0, locked=False, uuid="3032265c-97f4-4d9b-8dc7-4ed74be4c451", path="/c0985a32-36b2-4121-8914-babb7899856a", nets=[("1", "VBUS"), ("2", "GND")], ref_at=(23.4, 21.7), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.14058, -0.51), (0.14058, -0.51))]), (1, 0.15, [((-0.14058, 0.51), (0.14058, 0.51))])])
Footprint("pcbc:SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL", source="components/UMW/USBLC6-2SC6/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod", reference="U3", value="USBLC6-2SC6", at=(2.2, 16.7), angle=0, locked=False, uuid="31e15b92-f4a8-4c34-84df-534b8c35ea0d", path="/883943b4-4154-44bb-815e-2fd945747b15", nets=[("1", "/USB_DP"), ("2", "GND"), ("3", "/USB_DN"), ("4", "/USB_DN"), ("5", "VBUS"), ("6", "/USB_DP")], ref_at=(2.2, 16.7), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[3], cut=[])
Footprint("pcbc:SOT-23-5_L3.0-W1.7-P0.95-LS2.8-BR", source="components/TI/LMV321IDBVR/SOT-23-5_L3.0-W1.7-P0.95-LS2.8-BR.kicad_mod", reference="U5", value="LMV321IDBVR", at=(19.5, 13), angle=90, locked=False, uuid="37c97557-2fb1-418c-80a2-9dd0f7eb2a8c", path="/8f498d0a-bbf5-472d-88b9-068d53f9b159", nets=[("1", "/T_DIV"), ("2", "GND"), ("3", "/T_OUT"), ("4", "/T_OUT"), ("5", "3V3")], ref_at=(19.5, 13), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[6, 7, 9], cut=[(0, 0.15, [((-0.9, -1.55), (-0.9, -1.475001))]), (1, 0.15, [((-0.9, -1.55), (0.9, -1.55))]), (2, 0.15, [((-0.9, -0.424999), (-0.9, 0.424999))]), (3, 0.15, [((-0.9, 1.475001), (-0.9, 1.55))]), (4, 0.15, [((-0.9, 1.55), (0.9, 1.55))]), (5, 0.15, [((0.9, -1.55), (0.9, -1.475001))]), (8, 0.15, [((0.9, 1.475001), (0.9, 1.55))])])
Footprint("pcbc:SW_SPST_B3U-1000P", source="components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod", reference="SW_BOOT", value="B3U-1000P", at=(19.45, 0.75), angle=90, locked=False, uuid="38b05609-3a45-4674-86ab-b371aa4fc2df", path="/c8928e28-9db9-4616-88e8-647741c3379a", nets=[("1", "/BOOT"), ("2", "GND")], ref_at=(14.55, -1.7), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-1.65, -1.4), (1.65, -1.4))]), (1, 0.15, [((-1.65, -1.1), (-1.65, -1.4))]), (2, 0.15, [((-1.65, 1.1), (-1.65, 1.4))]), (3, 0.15, [((-1.65, 1.4), (1.65, 1.4))]), (4, 0.15, [((1.65, -1.4), (1.65, -1.1))]), (5, 0.15, [((1.65, 1.4), (1.65, 1.1))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID1", value="Fiducial_1mm_Mask2mm", at=(25.7, -2.9), angle=0, locked=False, uuid="40ce3105-caa6-4101-85bb-74d27890a647", path="", nets=[], ref_at=(25.7, -2.9), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:SW_SPST_B3U-1000P", source="components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod", reference="SW_RST", value="B3U-1000P", at=(23.95, 6.2), angle=0, locked=False, uuid="41cf1783-d9af-4a38-8f3f-cb6734aaf48e", path="/7fe967d4-09b7-494e-8145-6511ddd21160", nets=[("1", "/EN"), ("2", "GND")], ref_at=(23.95, 6.2), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-1.65, -1.4), (1.65, -1.4))]), (1, 0.15, [((-1.65, -1.1), (-1.65, -1.4))]), (2, 0.15, [((-1.65, 1.1), (-1.65, 1.4))]), (3, 0.15, [((-1.65, 1.4), (1.65, 1.4))]), (4, 0.15, [((1.65, -1.4), (1.65, -1.1))]), (5, 0.15, [((1.65, 1.4), (1.65, 1.1))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID2", value="Fiducial_1mm_Mask2mm", at=(25.7, 19), angle=0, locked=False, uuid="482418b0-cbff-4395-8048-edea1658b1e6", path="", nets=[], ref_at=(25.7, 19), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:USB-C_SMD-TYPE-C-31-M-12_1", source="components/HRO/TYPE-C-31-M-12/USB-C_SMD-TYPE-C-31-M-12_1.kicad_mod", reference="J1", value="TYPE-C-31-M-12", at=(8.9, 18.25), angle=0, locked=True, uuid="484a4f5f-e169-4b2c-8587-1a6e124cc5ca", path="/5a35c4b7-920d-4980-8447-195a72c95511", nets=[("1", "GND"), ("2", "GND"), ("3", "GND"), ("4", "GND"), ("A1B12", "GND"), ("A4B9", "VBUS"), ("A5", "/CC1"), ("A6", "/USB_DP"), ("A7", "/USB_DN"), ("B1A12", "GND"), ("B4A9", "VBUS"), ("B5", "/CC2"), ("B6", "/USB_DP"), ("B7", "/USB_DN")], ref_at=(8.9, 18.25), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[3, 5], cut=[(0, 0.25, [((-4.47, 1.306272), (-4.47, -0.446272))]), (1, 0.25, [((-4.47, 4.749999), (-4.47, 3.633728))]), (2, 0.25, [((4.47, 1.306272), (4.47, -0.446272))]), (4, 0.25, [((4.47, 4.749999), (4.47, 3.633728))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_CC1", value="5.1k", at=(3.35, 21.25), angle=270, locked=False, uuid="5811579b-daa6-4cd1-84a9-2fd4aee99325", path="/35a2be24-c4a1-4097-8c00-597874f6de74", nets=[("1", "/CC1"), ("2", "GND")], ref_at=(3.35, 21.25), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_G", value="100R", at=(18.35, 9.1), angle=90, locked=False, uuid="58fad7b2-85ac-409d-8250-032d058148e2", path="/3ae660f2-98f8-4804-8a58-4a48d1230418", nets=[("1", "/DRV"), ("2", "/GATE")], ref_at=(18.35, 9.1), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL", source="components/DIODES/AP2112K-3.3TRG1/SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod", reference="U2", value="AP2112K-3.3TRG1", at=(15.85, 20.5), angle=270, locked=False, uuid="7b313b3f-1789-44a1-8e16-ca9d7b67dda5", path="/1297f55f-793d-47d1-8d90-3e1f1cf6a015", nets=[("1", "VBUS"), ("2", "GND"), ("3", "VBUS"), ("5", "3V3")], ref_at=(15.85, 20.5), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[4, 5], cut=[(0, 0.25, [((-1.39, -0.5), (-1.380872, -0.5)), ((-0.519128, -0.5), (0.519128, -0.5)), ((1.380872, -0.5), (1.41, -0.5))]), (3, 0.25, [((1.41, 0.5), (1.380872, 0.5)), ((0.519128, 0.5), (0.430872, 0.5)), ((-0.430872, 0.5), (-0.519128, 0.5)), ((-1.380872, 0.5), (-1.39, 0.5))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_EN", value="1uF", at=(18.75, 10.55), angle=0, locked=False, uuid="7b986cd2-2fdf-434a-8407-1d496c0c4177", path="/18209a93-da84-4039-8f13-c1a268f696be", nets=[("1", "/EN"), ("2", "GND")], ref_at=(18.75, 10.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_SCL", value="4.7k", at=(18.35, 6.3), angle=270, locked=False, uuid="85d9646e-578c-489a-8f68-c91fb351ae0f", path="/43a6936a-769f-4baa-8cf6-43cd9ac9d52b", nets=[("1", "3V3"), ("2", "/SCL")], ref_at=(18.35, 6.3), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:CONN-TH_B2B-XH-A-LF-SN", source="components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.kicad_mod", reference="J_LOAD", value="B2B-XH-A(LF)(SN)", at=(26.65, 11.75), angle=270, locked=True, uuid="8f0524af-698f-4f1f-8e1c-4989c8b75a67", path="/c8dc9f2a-70f8-4be7-8cd1-f2d8cf7863bf", nets=[("1", "3V3"), ("2", "/LOAD")], ref_at=(27.15, 16.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[0, 8], cut=[(1, 0.25, [((-3.68, 1.02), (-3.68, -3.049999))]), (5, 0.25, [((3.68, -3.049999), (3.68, 1.02))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_VBUS_HF", value="100nF", at=(15.05, 22.65), angle=0, locked=False, uuid="98250056-8e45-475d-8da6-ecaee7c0de99", path="/afd6e0c9-e83d-465a-87e5-986706e5da49", nets=[("1", "VBUS"), ("2", "GND")], ref_at=(15.05, 22.65), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_NTC", value="10k NTC", at=(22.1, 10.1), angle=270, locked=False, uuid="9ee20bbe-fbe3-4695-8ce4-40ffbfd120ef", path="/d1cb3102-6f16-4ad0-8e21-7cda89a5605c", nets=[("1", "3V3"), ("2", "/T_DIV")], ref_at=(22.1, 10.1), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_BOOT", value="10k", at=(18.35, 4.1), angle=90, locked=False, uuid="a5aecba8-1460-4943-81f5-96af8b96f3b0", path="/c8761945-4d80-4030-8623-4a481c90388e", nets=[("1", "3V3"), ("2", "/BOOT")], ref_at=(18.35, 4.1), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_MCU", value="10uF", at=(2.4, 19.55), angle=180, locked=False, uuid="a65b9eed-d883-413a-8fc7-03a9a93f411d", path="/b1d00ce8-604d-4a36-817e-8e31fb3addb3", nets=[("1", "3V3"), ("2", "GND")], ref_at=(2.4, 19.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.14058, -0.51), (0.14058, -0.51))]), (1, 0.15, [((-0.14058, 0.51), (0.14058, 0.51))])])
Footprint("pcbc:LED-SMD_L1.6-W0.8-R-RD", source="components/KENTO/KT-0603R/LED-SMD_L1.6-W0.8-R-RD.kicad_mod", reference="D1", value="KT-0603R", at=(27.65, 1.5), angle=0, locked=False, uuid="b2d49f6e-c91a-48fb-8c66-022d3a9943ee", path="/67a8764b-c024-4b2c-848b-2f4526bba07e", nets=[("1", "/LED_A"), ("2", "GND")], ref_at=(27.65, -0.05), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[5, 10], cut=[(6, 0.25, [((0.074999, 0), (-0.074999, 0))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_OPA", value="100nF", at=(22.15, 12.35), angle=0, locked=False, uuid="b343be39-5f7e-4bd2-887f-7a55130c5e3a", path="/c9dd0941-53b4-4c84-81fa-93cf2ed6381f", nets=[("1", "3V3"), ("2", "GND")], ref_at=(22.15, 12.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID3", value="Fiducial_1mm_Mask2mm", at=(20.85, 19), angle=0, locked=False, uuid="b6cc6140-19ae-4306-841f-e3df8f80ad3b", path="", nets=[], ref_at=(20.85, 19), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_3V3_HF", value="100nF", at=(20.95, 15.45), angle=0, locked=False, uuid="c375e2bd-e232-4eec-8a66-42b996fffea9", path="/597ec35f-4746-43a3-8de2-65e83a657927", nets=[("1", "3V3"), ("2", "GND")], ref_at=(20.95, 15.45), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:LGA-8_BME280_BL", source="components/Bosch/BME280/LGA-8_BME280_BL.kicad_mod", reference="U4", value="BME280", at=(15.65, 16.9), angle=0, locked=False, uuid="c91d645b-7400-4dbc-84e8-58e0b4746292", path="/22b347f2-ccd7-46d5-8b4a-3bdff91fdc67", nets=[("1", "GND"), ("2", "3V3"), ("3", "/SDA"), ("4", "/SCL"), ("5", "GND"), ("6", "3V3"), ("7", "GND"), ("8", "3V3")], ref_at=(15.65, 16.9), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[2, 3], cut=[(0, 0.15, [((0.850775, -1.33), (-0.850775, -1.33))]), (1, 0.15, [((0.850775, 1.33), (-0.850775, 1.33))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_EN", value="10k", at=(20.6, 10.5), angle=180, locked=False, uuid="c9cec87c-13a6-4bad-8f40-885c3c391851", path="/e455f6b8-3d89-44cb-8166-0768c8d28541", nets=[("1", "3V3"), ("2", "/EN")], ref_at=(20.6, 10.5), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:SOT-23-3_L2.9-W1.3-P1.90-LS2.4-BR", source="components/AOS/AO3400A/SOT-23-3_L2.9-W1.3-P1.90-LS2.4-BR.kicad_mod", reference="Q1", value="AO3400A", at=(22.8, 1.7), angle=0, locked=False, uuid="d52dacc7-c1fd-4c3c-8a78-aa3541049c3a", path="/efb11b2a-b9ca-4c85-8e37-264473f9e6e1", nets=[("1", "/GATE"), ("2", "GND"), ("3", "/LOAD")], ref_at=(21, 4), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[5], cut=[(0, 0.15, [((-0.73, -1.53), (-0.73, -0.550001))]), (1, 0.15, [((-0.73, 1.53), (-0.73, 0.550001))]), (3, 0.15, [((0.73, -0.399999), (0.73, 0.399999))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_TDIV", value="10k", at=(21.75, 8.6), angle=180, locked=False, uuid="d7345852-5a61-445d-87c1-af87eba114d7", path="/06f412ae-c3eb-4ee1-80e4-008712c8d8b6", nets=[("1", "/T_DIV"), ("2", "GND")], ref_at=(21.75, 8.6), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_BME", value="100nF", at=(18.3, 20.05), angle=270, locked=False, uuid="da1ee7c9-399e-4978-8c0e-c5fa14b82aa6", path="/cfeba037-edc6-4aec-832b-7fcab9457bb8", nets=[("1", "3V3"), ("2", "GND")], ref_at=(18.3, 20.05), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:WIFIM-SMD_ESP32-C3-MINI-1", source="components/Espressif/ESP32-C3-MINI-1-N4/WIFIM-SMD_ESP32-C3-MINI-1.kicad_mod", reference="U1", value="ESP32-C3-MINI-1-N4", at=(12, 7.6), angle=90, locked=True, uuid="e4d864c0-a8ee-4e6b-8782-a4d5301e2383", path="/fb036bd1-8207-4967-8c87-170227c84a40", nets=[("1", "GND"), ("2", "GND"), ("3", "3V3"), ("8", "/EN"), ("11", "GND"), ("12", "/T_OUT"), ("13", "/DRV"), ("14", "GND"), ("16", "/LED"), ("18", "/SDA"), ("19", "/SCL"), ("23", "/BOOT"), ("26", "/USB_DN"), ("27", "/USB_DP"), ("36", "GND"), ("37", "GND"), ("38", "GND"), ("39", "GND"), ("40", "GND"), ("41", "GND"), ("42", "GND"), ("43", "GND"), ("44", "GND"), ("45", "GND"), ("46", "GND"), ("47", "GND"), ("48", "GND"), ("49", "GND"), ("50", "GND"), ("51", "GND"), ("52", "GND"), ("53", "GND")], ref_at=(13.45, 14.85), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[1, 5, 6], cut=[])
RuleArea("ANTENNA", layers=["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"], no=["tracks", "vias", "pads", "copperpour"], pts=[(0, 0), (6.4, 0), (6.4, 15), (0, 15)], uuid="072e505f-6070-4fcc-8352-b586a8136d55")
GrCircle(center=(21.15, 11.45), radius=0.2, layer="F.SilkS", uuid="067befb4-f872-4de0-85b5-a4920eb7b4fb")
GrCircle(center=(17.55, 15.5), radius=0.2, layer="F.SilkS", uuid="2fa4c2fd-cb2d-42ff-8abc-a40d8f0b9691")
GrCircle(center=(24.7, 1.95), radius=0.325, layer="F.SilkS", uuid="7b5cd81d-e70f-42a0-8c82-9bdeef802586")
GrPoly(pts=[(25.35, 1), (25.65, 1), (25.65, 2), (25.35, 2)], layer="F.SilkS", uuid="817ac45d-4814-479b-8e43-b3871ea428cd")
EdgeRect(start=(0, -7.25), end=(30.05, 23.35), width=0.05, layer="Edge.Cuts", uuid="8aacca31-155b-45c8-85ec-40cdbc92e003")
GrCircle(center=(7.8, 14.45), radius=0.2, layer="F.SilkS", uuid="acbf8e22-890b-40d6-8863-d06fb10959b7")
GrCircle(center=(23.75, 13.65), radius=0.5, layer="F.SilkS", uuid="bb588adc-f091-4329-8931-712dda9afddb")
GrCircle(center=(13.95, 18.75), radius=0.275, layer="F.SilkS", uuid="f7539a22-783d-4c5d-8404-996043cf64ad")
