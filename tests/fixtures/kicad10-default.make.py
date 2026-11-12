r"""The project file KiCad 10 creates for a new board, made by KiCad's own code: the fixture `pcbc_verify::severities`
is pinned against (docs/rust-architecture.md §25.9.3). Run with KiCad's bundled Python (a separate process; KiCad is
GPL), with a fresh, empty configuration home so no user setting reaches the defaults:

    D=$(mktemp -d); env -i PATH=/usr/bin:/bin HOME=$D KICAD_CONFIG_HOME=$D/kicad TMPDIR=$D \
        /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3 -I \
        kicad10-default.make.py $D/kicad10-default.kicad_pcb && cp $D/kicad10-default.kicad_pro .

`NewBoard` makes a board with its project; `SaveBoard` saves both, the project with every setting at KiCad's
default. pcbnew writes no `erc` section (the schematic editor's), so a project without one has KiCad's own ERC
defaults: that is how the arbiter's copy states them."""
import sys
import pcbnew

out = sys.argv[1]
board = pcbnew.NewBoard(out)
assert pcbnew.GetBuildVersion().startswith("10.0.6"), pcbnew.GetBuildVersion()
pcbnew.SaveBoard(out, board)
