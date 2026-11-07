# node: what an engineer pins on this board (owner, 2026-10-19: the core keeps only the decisions an engineer would
# really make; the generator drafts the rest from the physics, docs/rust-architecture.md §20).
# The USB-C on the south edge, the load connector on the east, the module at the west edge with its antenna over the
# keep-out. Everything else (the regulator, the sensor, the decaps, the switches) is the generator's draft.
Place("J1", edge="bottom")  # USB-C at the south edge
Place("J_LOAD", edge="right")  # load connector at the east edge
Place("U1", left=1, top=1, rotate=90)  # ESP32-C3-MINI, antenna at the west
# The antenna's keep-out at the west edge: the module's antenna area is the 5.4 mm of its 16.6 mm body past its 11.2 mm
# land (Espressif ESP32-C3-MINI-1 datasheet v2.2, Figure 11-1; the footprint's silk line at y = -5.6), so with the
# module at left=1 it runs to x = 6.4. edge="left": the board ends at the keep-out's face, whatever the draft does.
Keepout("ANTENNA", box=(0, 0, 6.4, 15), no=["tracks", "pads", "copperpour", "vias"], layers="all", edge="left")
