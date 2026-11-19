# layout.gen.star - written by `pcbc place` for blinky: the placement. BUILD OUTPUT.
# Never edit it, and never read it as design input: it is rewritten on every run.
# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines
# pasted there places the board the same. A '# auto' line is the generator's draft.
# The lines after '# The board' are the placed board, one KiCad primitive per line: layout.kicad_pcb is
# written from them. They are build output, never locks.
# airwire 1.340 mm: an engine objective (a tie-breaker), never an enforced number. Objective: pcbc physics objective (every load its own decap, the decoupling-loop and stated budgets by closed-form inductance on the placement model, net spans, octile length bounds; then room for the references; airwire a tie-breaker)
Outline(at=(-8.1, -7.1), width=18.1, height=14.2)  # derived: left free (provisional), right free (provisional), top free (provisional), bottom free (provisional)
Place("D1", at=(0.8, 0), rotate=0)  # auto: draft
Place("R1", at=(3.4, 0), rotate=180)  # auto: draft
Fiducial("FID1", at=(5.65, -2.75))  # auto
Fiducial("FID2", at=(5.65, 2.75))  # auto
Fiducial("FID3", at=(-3.75, 2.75))  # auto
SilkPoly(pts=[(-1.5, -0.5), (-1.2, -0.5), (-1.2, 0.5), (-1.5, 0.5)])  # auto: the mark of D1 pad 2
Ref("D1", at=(0.8, -1.55), rotate=0)  # auto
Ref("R1", at=(3.4, -1.15), rotate=0)  # auto
# The board, primitive by primitive (what layout.kicad_pcb is written from):
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID1", value="Fiducial_1mm_Mask2mm", fields=[], at=(5.65, -2.75), angle=0, locked=False, uuid="8bd022af-e181-4627-84ac-3f4481d5afa5", path="", nets=[], ref_at=(5.65, -2.75), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:LED-SMD_L1.6-W0.8-R-RD", source="components/KENTO/KT-0603R/LED-SMD_L1.6-W0.8-R-RD.kicad_mod", reference="D1", value="KT-0603R", fields=[("MPN", "KT-0603R"), ("LCSC", "C2286"), ("Manufacturer", "KENTO")], at=(0.8, 0), angle=0, locked=False, uuid="8c6e24c0-c91c-4db6-8edd-3bc22bdd72e0", path="/59b93ae4-77dc-42fb-8a38-4faec54ce1a6", nets=[("1", "LED"), ("2", "GND")], ref_at=(0.8, -1.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[5, 10], cut=[(6, 0.25, [((0.074999, 0), (-0.074999, 0))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID2", value="Fiducial_1mm_Mask2mm", fields=[], at=(5.65, 2.75), angle=0, locked=False, uuid="9b1b8823-a2f0-4787-811f-5ec33c165cb3", path="", nets=[], ref_at=(5.65, 2.75), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R1", value="1k", fields=[("MPN", "0402WGF1001TCE"), ("LCSC", "C21190"), ("Manufacturer", "UniOhm")], at=(3.4, 0), angle=180, locked=False, uuid="c8c5e3a7-e245-4cd7-87b7-042365fb78ff", path="/108e49ca-e630-434d-8218-01c152ad8326", nets=[("1", "VCC"), ("2", "LED")], ref_at=(3.4, -1.15), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[], cut=[(0, 0.15, [((-0.072385, -0.38), (0.072385, -0.38))]), (1, 0.15, [((-0.072385, 0.38), (0.072385, 0.38))])])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID3", value="Fiducial_1mm_Mask2mm", fields=[], at=(-3.75, 2.75), angle=0, locked=False, uuid="ddead1f2-719e-4117-8a80-f7abe75bea82", path="", nets=[], ref_at=(-3.75, 2.75), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[], cut=[])
EdgeRect(start=(-8.1, -7.1), end=(10, 7.1), width=0.05, layer="Edge.Cuts", uuid="37e98501-cbf4-414e-8704-9f42384b6a2d")
GrPoly(pts=[(-1.5, -0.5), (-1.2, -0.5), (-1.2, 0.5), (-1.5, 0.5)], layer="F.SilkS", uuid="c404a4ac-03ad-4878-80f8-571b56e8d16b")
