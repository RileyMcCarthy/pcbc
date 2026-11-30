r"""The fixture of pcb::flipped_footprint_matches_library, made by KiCad's own code. Run with KiCad's bundled Python
(a separate process; KiCad is GPL), from this directory, with a library directory holding Flip.kicad_mod:

    mkdir -p /tmp/Flip.pretty && cp Flip.kicad_mod /tmp/Flip.pretty/
    /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3 -I make.py \
        /tmp/Flip.pretty flipped.kicad_pcb flipped.json

Place the library footprint Flip three times on a fresh board through pcbnew (KiCad's own code): F1 on the front at
90 degrees, F2 flipped left-right, F3 flipped top-bottom, both after a quarter turn; save the board, and dump KiCad's
own absolute pad centres and angles and every drawing's points (a line's or rectangle's ends, an arc's start, middle
and end, a circle's centre and rim point, a polygon's corners) as the known answers."""
import json, sys
import pcbnew
lib, out_board, out_json = sys.argv[1], sys.argv[2], sys.argv[3]
board = pcbnew.BOARD()
mm = pcbnew.FromMM
answers = {"version": pcbnew.GetBuildVersion(), "footprints": {}}
for ref, x, flip in [("F1", 20, None), ("F2", 40, pcbnew.FLIP_DIRECTION_LEFT_RIGHT), ("F3", 60, pcbnew.FLIP_DIRECTION_TOP_BOTTOM)]:
    fp = pcbnew.FootprintLoad(lib, "Flip")
    fp.SetReference(ref)
    board.Add(fp)
    fp.SetPosition(pcbnew.VECTOR2I(mm(x), mm(30)))
    fp.SetOrientationDegrees(90)
    if flip is not None:
        fp.Flip(fp.GetPosition(), flip)
    pads = {}
    for p in fp.Pads():
        pos = p.GetPosition()
        pads[p.GetNumber()] = {"at_nm": [pos.x, pos.y], "angle": p.GetOrientation().AsDegrees(), "layers": [board.GetLayerName(l) for l in p.GetLayerSet().Seq()]}
    lines = []
    xy = lambda v: [v.x, v.y]
    for g in fp.GraphicalItems():
        if g.GetClass() == "PCB_SHAPE":
            kind = g.GetShapeStr()
            if g.GetShape() == pcbnew.SHAPE_T_ARC:
                pts = [xy(g.GetStart()), xy(g.GetArcMid()), xy(g.GetEnd())]
            elif g.GetShape() == pcbnew.SHAPE_T_CIRCLE:
                pts = [xy(g.GetCenter()), xy(g.GetEnd())]
            elif g.GetShape() == pcbnew.SHAPE_T_POLY:
                o = g.GetPolyShape().Outline(0)
                pts = [xy(o.CPoint(i)) for i in range(o.PointCount())]
            else:
                pts = [xy(g.GetStart()), xy(g.GetEnd())]
            lines.append({"layer": board.GetLayerName(g.GetLayer()), "shape": kind, "pts_nm": pts})
    p = fp.GetPosition()
    answers["footprints"][ref] = {"at_nm": [p.x, p.y], "angle": fp.GetOrientation().AsDegrees(), "back": fp.IsFlipped(), "pads": pads, "drawings": lines}
pcbnew.SaveBoard(out_board, board)
json.dump(answers, open(out_json, "w"), indent=1, sort_keys=True)
print("ok", answers["version"])
