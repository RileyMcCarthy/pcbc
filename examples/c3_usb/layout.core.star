# c3_usb: what an engineer pins on this board (owner, 2026-10-19: the core keeps only the decisions an engineer would
# really make; the generator drafts the rest from the physics, docs/rust-architecture.md §20).
# The USB-C on the south edge; the module at the west edge with its antenna over the keep-out.
Place("J1", edge="bottom")  # USB-C at the south edge
Place("U1", left=1, top=1, rotate=90)  # ESP32-C3-MINI, antenna at the west
Keepout("ANTENNA", box=(0, 0, 4, 15), no=["tracks", "pads", "copperpour", "vias"], layers="all")  # the antenna's keep-out
