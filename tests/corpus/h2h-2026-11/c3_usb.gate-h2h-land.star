# What the gate states, on the J1 land the h2h supplied (SPEC-c3_usb's): the spec the corpus boards were drawn
# against, so the one §25.8.1's c3_usb matrix measures them by. On the gate's own land (c3_usb.gate.star) no corpus
# board has J1's pads.
load("c3_usb_spec.star", "c3_usb")
load("c3_usb_gate.star", "GATE", "antenna", "volts")

c3_usb(**GATE)
antenna()
volts()
