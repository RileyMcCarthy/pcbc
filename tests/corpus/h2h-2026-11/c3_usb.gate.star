# SPEC-c3_usb with what the gate states (docs/rust-architecture.md §25.14.1, §25.16), on the gate's J1 land.
load("c3_usb_spec.star", "c3_usb")
load("c3_usb_gate.star", "GATE", "antenna", "gate_j1", "volts")

c3_usb(j1 = gate_j1, **GATE)
antenna()
volts()
