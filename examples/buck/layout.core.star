# buck: what an engineer pins on this board (owner, 2026-10-19: the core keeps only the decisions an engineer would
# really make; the generator drafts the rest from the physics, docs/rust-architecture.md §20).
# The input on the west edge, the output on the east; the regulator, its inductor, decaps and dividers are drafts.
Place("J_IN", edge="left")  # input connector
Place("J_OUT", edge="right")  # output connector
# The switch node: TI's layout guideline is to "keep the SW trace as physically short and wide as practical" (TPS54202
# SLVSD26C 7.4.1), and SW's span is held to 6 mm (buck.star). The inductor stands at the SW pin and the boot capacitor
# on the SW node beside it: the drafts alone left SW 7.35 mm across once each decap is drafted straight after its load
# (docs/rust-architecture.md §23 #31).
Place("L1", to="U1.SW")
Place("C_BOOT", to="L1.1")
