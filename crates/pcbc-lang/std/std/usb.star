# USB interface standards: the numbers each standard itself fixes, with the citation. A number the standard does not
# fix (a board's skew budget from an app note) is not here; a board that wants it writes it with its own source.
#
#   load("@pcbc//std/usb.star", "usb2_hs")
#   Pair("USB_DP", "USB_DN", standard = usb2_hs)

usb2_hs = {
    "name": "USB 2.0 high speed",
    "source": "Universal Serial Bus Specification Revision 2.0 (2000), chapter 7: 90 ohm +-15 % differential",
    "z_diff_ohm": 90,
    "z_tol_pct": 15,
}
