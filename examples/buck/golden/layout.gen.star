# layout.gen.star - written by `pcbc place` for buck: the placement. BUILD OUTPUT.
# Never edit it, and never read it as design input: it is rewritten on every run.
# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines
# pasted there places the board the same. A '# auto' line is the generator's draft.
# The lines after '# The board' are the placed board, one KiCad primitive per line: layout.kicad_pcb is
# written from them. They are build output, never locks.
# airwire 106.364 mm: an engine objective (a tie-breaker), never an enforced number. Objective: pcbc physics objective (every load its own decap, the decoupling-loop and stated budgets by closed-form inductance on the placement model, net spans, octile length bounds; then room for the references; airwire a tie-breaker)
Outline(at=(-19.3, -9.7), width=30.3, height=23.35)  # derived: left edge J_IN, right edge J_OUT, top free (provisional), bottom free (provisional)
Place("U1", at=(0.3, -0.05), rotate=0)  # auto: draft
Place("C_IN1", at=(0.3, 2.85), rotate=180)  # auto: draft
Place("C_IN2", at=(3, 1.9), rotate=90)  # auto: draft
Place("L1", to="U1.SW")  # core; at=(-6.4, 1.1), rotate=0
Place("C_BOOT", to="L1.1")  # core; at=(-1.45, 4.75), rotate=90
Place("C_OUT1", at=(-8.6, 5.65), rotate=0)  # auto: draft
Place("C_OUT2", at=(-11.3, 6.35), rotate=90)  # auto: draft
Place("J_IN", edge="left", top=-0.9, rotate=90)  # core edge; at=(-15.9, 2.8), rotate=90
Place("J_OUT", edge="right", top=-0.9, rotate=270)  # core edge; at=(7.6, 2.8), rotate=270
Place("R_EN1", at=(0.8, -2.35), rotate=180)  # auto: draft
Place("R_EN2", at=(-0.7, -2.75), rotate=270)  # auto: draft
Place("R_FB_BOT", at=(2.55, -1.7), rotate=90)  # auto: draft
Place("R_FB_TOP", at=(4.05, -1.65), rotate=180)  # auto: draft
Fiducial("FID1", at=(6.65, -5.35))  # auto
Fiducial("FID2", at=(6.65, 9.3))  # auto
Fiducial("FID3", at=(-14.95, 9.3))  # auto
SilkCircle(at=(-13, 0.9), diameter=1)  # auto: the mark of J_IN pad 1
SilkCircle(at=(4.7, 4.7), diameter=1)  # auto: the mark of J_OUT pad 1
Ref("C_BOOT", at=(1.75, 6), rotate=0)  # auto
Ref("C_IN1", at=(1.2, 4.45), rotate=0)  # auto
# Ref("C_IN2"): not printed (place.ref_hidden)
Ref("C_OUT1", at=(-4.65, 7.15), rotate=0)  # auto
Ref("C_OUT2", at=(-9.8, 10.3), rotate=90)  # auto
Ref("J_IN", at=(-16.9, 8.15), rotate=90)  # auto
Ref("J_OUT", at=(8.55, -3.3), rotate=90)  # auto
Ref("L1", at=(-10.7, -3.15), rotate=90)  # auto
Ref("R_EN1", at=(1.75, -5), rotate=90)  # auto
Ref("R_EN2", at=(-1.8, -5.65), rotate=90)  # auto
Ref("R_FB_BOT", at=(3.65, -5.7), rotate=90)  # auto
# Ref("R_FB_TOP"): not printed (place.ref_hidden)
Ref("U1", at=(-1.85, -2), rotate=90)  # auto
# The board, primitive by primitive (what layout.kicad_pcb is written from):
Footprint("pcbc:C_0805_2012Metric", source="@pcbc//footprints/C_0805_2012Metric.kicad_mod", reference="C_IN1", value="22uF", at=(0.3, 2.85), angle=180, locked=False, uuid="02561868-a9da-4678-88d3-be63e037b6cb", path="/5ef6cda8-0ad7-45b2-8049-d3a2175e7ba7", nets=[("1", "VIN"), ("2", "GND")], ref_at=(1.2, 4.45), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.261252, -0.735), (0.261252, -0.735))]), (1, 0.15, [((-0.261252, 0.735), (0.261252, 0.735))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID1", value="Fiducial_1mm_Mask2mm", at=(6.65, -5.35), angle=0, locked=False, uuid="1de7a532-c42c-44e2-8235-cac88ceae6e2", path="", nets=[], ref_at=(6.65, -5.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_EN1", value="511k", at=(0.8, -2.35), angle=180, locked=False, uuid="247512fd-de39-4fbf-8b8e-35085567c445", path="/7eefcba4-bfcf-4157-87e2-23b56c58ec56", nets=[("1", "VIN"), ("2", "/EN")], ref_at=(1.75, -5), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_EN2", value="105k", at=(-0.7, -2.75), angle=270, locked=False, uuid="2be3ea86-8825-4924-8347-30df76af0104", path="/2528de4d-e0a4-48f4-844c-2508606f8ea8", nets=[("1", "/EN"), ("2", "GND")], ref_at=(-1.8, -5.65), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_FB_BOT", value="13.3k", at=(2.55, -1.7), angle=90, locked=False, uuid="2f2a8f8f-67f0-486a-8f82-b2d65b61bb81", path="/ec87bb1a-c717-4b76-8b8c-d56687ddb6f8", nets=[("1", "/FB"), ("2", "GND")], ref_at=(3.65, -5.7), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:C_0805_2012Metric", source="@pcbc//footprints/C_0805_2012Metric.kicad_mod", reference="C_OUT2", value="22uF", at=(-11.3, 6.35), angle=90, locked=False, uuid="2f4037ec-ea5e-4e44-89d4-1f7b08a86490", path="/3e7b450b-31f0-44c3-8e0c-085887f44a46", nets=[("1", "5V"), ("2", "GND")], ref_at=(-9.8, 10.3), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.261252, -0.735), (0.261252, -0.735))]), (1, 0.15, [((-0.261252, 0.735), (0.261252, 0.735))])])
Footprint("pcbc:C_0805_2012Metric", source="@pcbc//footprints/C_0805_2012Metric.kicad_mod", reference="C_OUT1", value="22uF", at=(-8.6, 5.65), angle=0, locked=False, uuid="3b7a25ca-7176-4e61-86fd-591c62139d2b", path="/1196aec9-e594-46b3-8159-7bb4624aa104", nets=[("1", "5V"), ("2", "GND")], ref_at=(-4.65, 7.15), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.261252, -0.735), (0.261252, -0.735))]), (1, 0.15, [((-0.261252, 0.735), (0.261252, 0.735))])])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_BOOT", value="100nF", at=(-1.45, 4.75), angle=90, locked=True, uuid="40dbec14-e610-455f-8361-d80ed214f389", path="/99d0193e-a73d-4bde-8da4-3bef599194ba", nets=[("1", "/BOOT"), ("2", "/SW")], ref_at=(1.75, 6), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.02835, -0.36), (0.02835, -0.36))]), (1, 0.15, [((-0.02835, 0.36), (0.02835, 0.36))])])
Footprint("pcbc:C_0805_2012Metric", source="@pcbc//footprints/C_0805_2012Metric.kicad_mod", reference="C_IN2", value="22uF", at=(3, 1.9), angle=90, locked=False, uuid="455b9ff0-4ac2-4659-8a54-232fb5eb77b7", path="/5d9fc50e-f3c8-45b7-8bd6-c6440629a606", nets=[("1", "VIN"), ("2", "GND")], ref_at=(3, 1.9), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.261252, -0.735), (0.261252, -0.735))]), (1, 0.15, [((-0.261252, 0.735), (0.261252, 0.735))])])
Footprint("pcbc:CONN-TH_B2B-XH-A-LF-SN", source="components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.kicad_mod", reference="J_IN", value="B2B-XH-A(LF)(SN)", at=(-15.9, 2.8), angle=90, locked=True, uuid="485b8e0b-6769-4cfa-8f7a-f56d71d86ac5", path="/f38c8de9-5ca0-4ece-8049-a8c86ca80a50", nets=[("1", "VIN"), ("2", "GND")], ref_at=(-16.9, 8.15), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[0, 8], cut=[(1, 0.25, [((-3.68, 1.02), (-3.68, -3.074999))]), (5, 0.25, [((3.68, -3.074999), (3.68, 1.02))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID2", value="Fiducial_1mm_Mask2mm", at=(6.65, 9.3), angle=0, locked=False, uuid="4cc327dc-0e94-4198-886b-22e0cc4ba5c6", path="", nets=[], ref_at=(6.65, 9.3), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL", source="components/TI/TPS54202DDCR/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod", reference="U1", value="TPS54202DDCR", at=(0.3, -0.05), angle=0, locked=False, uuid="81f08f99-e90b-4022-88a2-f0e712ef5423", path="/48a09477-19cb-4eac-85e3-46286713b403", nets=[("1", "GND"), ("2", "/SW"), ("3", "VIN"), ("4", "/FB"), ("5", "/EN"), ("6", "/BOOT")], ref_at=(-1.85, -2), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[3], cut=[])
Footprint("pcbc:IND-SMD_L7.0-W6.6_FXL0630", source="components/Changjiang/FXL0630-150-M/IND-SMD_L7.0-W6.6_FXL0630.kicad_mod", reference="L1", value="15uH", at=(-6.4, 1.1), angle=0, locked=True, uuid="8473ed46-97e9-46a0-8396-541eb2afb133", path="/462b6921-0ccd-4197-8773-2ca4f60e2f2b", nets=[("1", "/SW"), ("2", "5V")], ref_at=(-10.7, -3.15), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[6], cut=[(1, 0.15, [((-3.58, -2.035001), (-3.58, -3.38))]), (2, 0.15, [((-3.58, 2.035001), (-3.58, 3.38))]), (4, 0.15, [((3.58, -3.38), (3.58, -2.035001))]), (5, 0.15, [((3.58, 3.38), (3.58, 2.035001))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID3", value="Fiducial_1mm_Mask2mm", at=(-14.95, 9.3), angle=0, locked=False, uuid="9c444eb7-ec2e-43a0-8711-35684bea67cb", path="", nets=[], ref_at=(-14.95, 9.3), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:CONN-TH_B2B-XH-A-LF-SN", source="components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.kicad_mod", reference="J_OUT", value="B2B-XH-A(LF)(SN)", at=(7.6, 2.8), angle=270, locked=True, uuid="c5ac289e-4245-4b87-809c-59dda070cd21", path="/22bad104-77e2-4ede-8f3b-6c58314d64c5", nets=[("1", "5V"), ("2", "GND")], ref_at=(8.55, -3.3), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[0, 8], cut=[(1, 0.25, [((-3.68, 1.02), (-3.68, -3.074999))]), (5, 0.25, [((3.68, -3.074999), (3.68, 1.02))])])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_FB_TOP", value="100k", at=(4.05, -1.65), angle=180, locked=False, uuid="ddbc2ffe-8eb9-4462-8467-6a85c8729945", path="/df0d7931-c77b-41f8-808a-104735eacc05", nets=[("1", "5V"), ("2", "/FB")], ref_at=(4.05, -1.65), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
GrCircle(center=(-13, 0.9), radius=0.5, layer="F.SilkS", uuid="0e3531ac-7381-4fa8-81c4-da87c9cf4df7")
GrCircle(center=(4.7, 4.7), radius=0.5, layer="F.SilkS", uuid="c006a664-6f13-481a-8bd1-fdb9dd72ad67")
EdgeRect(start=(-19.3, -9.7), end=(11, 13.65), width=0.05, layer="Edge.Cuts", uuid="ee5c4021-fdb9-4d93-80c3-5824b8ffb041")
