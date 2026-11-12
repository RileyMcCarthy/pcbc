# SPEC-c3_usb as written (docs/rust-architecture.md §25.14.1): no rise, no pair tolerance, no budgets. The current and
# pair verdicts are therefore not checked, each with its missing input: the expected base answer.
load("c3_usb_spec.star", "c3_usb")

c3_usb()
