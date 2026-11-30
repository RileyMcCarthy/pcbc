# opamps: where each part goes (docs/direction.md §2).
Place("U1", position="absolute", left=4, top=4, locked=True, reason="first op-amp")
Place("U2", position="absolute", left=14, top=4, locked=True, reason="second op-amp")
Place("U3", position="absolute", left=24, top=4, locked=True, reason="third op-amp")
Place("R1", to="U1.OUTB", reason="feedback")
Place("R2", to="U1.INB-", reason="feedback to ground")
Place("C1", to="U1.VCC", reason="decoupling")
Place("C2", to="U2.V+", reason="decoupling")
Place("C3", to="U3.V+", reason="decoupling")
