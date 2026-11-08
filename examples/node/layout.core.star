# node: what an engineer pins on this board (owner, 2026-10-19: the core keeps only the decisions an engineer would
# really make; the generator drafts the rest from the physics, docs/rust-architecture.md §20).
# The USB-C on the south edge, the load connector on the east, the module at the west edge with its antenna over the
# keep-out. Everything else (the regulator, the sensor, the decaps, the switches) is the generator's draft.
Place("J1", edge="bottom")  # USB-C at the south edge
Place("J_LOAD", edge="right")  # load connector at the east edge
Place("U1", edge="left", top=0, rotate=90)  # ESP32-C3-MINI, antenna at the west, its tip on the edge
# The antenna's keep-out, sized from Espressif's documents (owner, 2026-11-07, docs/rust-architecture.md §23 #24):
# - the antenna area is the 5.4 mm of the module's 16.6 mm body past its 11.2 mm land (ESP32-C3-MINI-1 & MINI-1U
#   Datasheet v2.2, Figure 11-1 "Antenna Area"; the footprint's silk line at y = -5.6), so with the module at left=0 it
#   is x = 0 to 5.4 and y = 0 to 13.2 (the module's 13.2 mm width);
# - the antenna area is the module's own keepout zone (its datasheet, Figure 3-1 Note A), the antenna is best at the
#   base board's edge with its feed point close to it, and the clearance area reaches at least 15 mm past each side of the antenna and past its tip, with the base board cut away in it
#   (ESP32-C3 Hardware Design Guidelines, PCB Layout Design, "General Principles of PCB Layout for Modules", figure
#   "Keepout Zone for ESP32-C3 Module's Antenna": Min15 on both sides and above, the board notched to the antenna
#   area's depth; https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32c3/pcb-layout-design.html,
#   read 2026-11-07).
# The tip on the west edge and the antenna's north side on the north edge put the clearance past the tip and north of
# it off the board. South of it, the 15 mm the guide clears runs along the west edge: nothing stands there.
# A rectangular outline cannot cut that notch away, so its board material stays (§23, open).
Keepout("ANTENNA", box=(0, 0, 5.4, 13.2), no=["tracks", "pads", "copperpour", "vias"], layers="all", edge="top")
Keepout("ANTENNA_CLEAR", box=(0, 13.2, 5.4, 28.2), no=["tracks", "pads", "copperpour", "vias", "footprints"], layers="all", edge="left")
