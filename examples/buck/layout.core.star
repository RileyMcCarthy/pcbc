# buck: what an engineer pins on this board (owner, 2026-10-19: the core keeps only the decisions an engineer would
# really make; the generator drafts the rest from the physics, docs/rust-architecture.md §20).
# The input on the west edge, the output on the east; the regulator, its inductor, decaps and dividers are drafts.
Place("J_IN", edge="left")  # input connector
Place("J_OUT", edge="right")  # output connector
