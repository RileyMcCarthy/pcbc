r"""The fixture of pcb::kicad_writes_its_numbers_so, made by KiCad's own code. Run with KiCad's bundled Python (a
separate process; KiCad is GPL), from this directory, with a library directory holding C.kicad_mod:

    mkdir -p /tmp/C.pretty && cp C.kicad_mod /tmp/C.pretty/
    /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3 -I make.py \
        /tmp/C.pretty numbers.kicad_pcb numbers.json

Place the library footprint C (a custom pad written without `options`, and a rect pad) eight times on a fresh board
through pcbnew, turn each one's pad 2 by an angle and make it a rounded rectangle with a ratio of that angle / 1000,
save the board, and dump the angles and ratios as pcbnew holds them (doubles) beside the text it wrote. The board shows
how KiCad writes numbers: an angle as C's %.10g (`5e-05`, `1.234567891e-08`, `360` for −1e-12), a ratio with up to 16
places; and the anchor KiCad gives a custom pad written without options."""
import json, sys
import pcbnew
lib, out_board, out_json = sys.argv[1], sys.argv[2], sys.argv[3]
board = pcbnew.BOARD()
angles = [0.0001234567891, 5e-5, 359.99999999999, 1 / 3, 90.0000000001, 1.234567891e-8, -1e-12, 179.123456789123]
answers = {"version": pcbnew.GetBuildVersion(), "pads": []}
for i, v in enumerate(angles):
    fp = pcbnew.FootprintLoad(lib, "C")
    board.Add(fp)
    fp.SetPosition(pcbnew.VECTOR2I(10000000 * (i + 1), 0))
    pad = fp.Pads()[1]
    pad.SetOrientation(pcbnew.EDA_ANGLE(v, pcbnew.DEGREES_T))
    pad.SetShape(pcbnew.PAD_SHAPE_ROUNDRECT)
    pad.SetRoundRectRadiusRatio(v / 1000.0)
    custom = fp.Pads()[0]
    answers["pads"].append({
        "x_nm": fp.GetPosition().x,
        "angle_set": v,
        "angle": pad.GetOrientation().AsDegrees(),
        "rratio": pad.GetRoundRectRadiusRatio(),
        "custom_anchor_is_circle": custom.GetAnchorPadShape(pcbnew.F_Cu) == pcbnew.PAD_SHAPE_CIRCLE,
        "custom_clearance_is_outline": custom.GetCustomShapeInZoneOpt() == pcbnew.CUSTOM_SHAPE_ZONE_MODE_OUTLINE,
    })
pcbnew.SaveBoard(out_board, board)
json.dump(answers, open(out_json, "w"), indent=1, sort_keys=True)
print("ok", answers["version"])
