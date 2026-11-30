# USB interface numbers: the physics each standard itself fixes, with the citation, as plain statement keywords. The
# language knows no interface (direction §0.7: "USB is not a configuration"); a board splices a dict into the
# statement that states the physics, and every number keeps this citation as its source=:
#
#   load("@pcbc//std/usb.star", "usb2_hs")
#   Pair("USB_DP", "USB_DN", gap_mm = 0.15, **usb2_hs)
#
# A number the standard does not fix (a board's skew budget from an app note) is not here; a board that wants it
# writes it on its own statement with its own source.

usb2_hs = {
    "z_diff_ohm": 90,
    "z_tol_pct": 15,
    "source": "Universal Serial Bus Specification Revision 2.0 (2000), chapter 7: 90 ohm +-15 % differential",
}
