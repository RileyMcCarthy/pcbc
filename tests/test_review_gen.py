"""The review's gen tab shows the gen file the reviewed board was emitted from — `routed/layout.gen.py` after
`pcbc build`, `placed/layout.gen.py` after `pcbc pcb` — names which, and checks it against the build's own record
of it; a mismatch is named stale and the file is not shown (2026-10-17: the tab showed `placed/layout.gen.py`
whatever board the page reviewed)."""

from __future__ import annotations

import json
from pathlib import Path

from pcbc.build import EMITTED, INPUTS, _sha
from pcbc.review import _review_sources, render_html, review_gen


# ------------------------------------------------------------------------------------------- the gen tab


def _routed(layout: Path, *, stamp: bool = True, emitted: bool = False) -> None:
    (layout / "routed").mkdir(parents=True)
    (layout / "routed" / "layout.gen.py").write_text('Seg("LED", (0, 0), (1, 0))\n')
    (layout / "routed" / "layout.kicad_pcb").write_text("(kicad_pcb)\n")
    rec = {"gen": _sha(layout / "routed" / "layout.gen.py"), "routed": _sha(layout / "routed" / "layout.kicad_pcb")}
    if stamp:
        (layout / INPUTS).write_text(json.dumps(rec))
    if emitted:
        (layout / "routed" / EMITTED).write_text(json.dumps(rec))
    (layout / "placed").mkdir(parents=True)
    (layout / "placed" / "layout.gen.py").write_text('Place("R1", at=(1, 1), rot=0.0)\n')


def test_the_gen_tab_shows_the_routed_gen_for_a_routed_board_checked_against_the_route_stamp(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    _routed(layout)
    g = review_gen(layout, layout / "routed" / "layout.kicad_pcb", tmp_path)
    assert g["stale"] is None and g["path"] == "layout/b/routed/layout.gen.py" and g["stage"] == "route" and g["record"] == INPUTS
    assert g["text"] == 'Seg("LED", (0, 0), (1, 0))\n'
    # A fab board was made from the routed board: its gen file is the route's.
    (layout / "fab").mkdir()
    assert review_gen(layout, layout / "fab" / "layout.kicad_pcb", tmp_path)["path"] == "layout/b/routed/layout.gen.py"
    src = _review_sources(tmp_path / "b.py", layout, layout / "routed" / "layout.kicad_pcb")
    page = render_html(title="b", board_mm=(1, 1), layers=2, stackup="s", pcb_name="p", source_text="", sch_svg=None, front_svg=None,
                       back_svg=None, copper_svg=None, silk_svg=None, glb_b64=None, bom_rows=[], notes=[], sources=src)
    assert '<label for="tab-placegen" data-tab="placegen">routed/layout.gen.py</label>' in page
    assert "layout/b/routed/layout.gen.py: the gen file the route stage emitted the reviewed board from" in page
    assert "Seg(&quot;LED&quot;" in page and "Place(&quot;R1&quot;" not in page


def test_an_edited_gen_or_another_builds_board_is_named_stale_and_not_shown(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    _routed(layout)
    (layout / "routed" / "layout.gen.py").write_text('Seg("LED", (0, 0), (2, 0))\n')
    g = review_gen(layout, layout / "routed" / "layout.kicad_pcb", tmp_path)
    assert g["text"] is None and g["stale"].startswith("layout/b/routed/layout.gen.py is stale and not shown: its sha256 is "), g
    src = _review_sources(tmp_path / "b.py", layout, layout / "routed" / "layout.kicad_pcb")
    page = render_html(title="b", board_mm=(1, 1), layers=2, stackup="s", pcb_name="p", source_text="", sch_svg=None, front_svg=None,
                       back_svg=None, copper_svg=None, silk_svg=None, glb_b64=None, bom_rows=[], notes=[], sources=src)
    assert "(2, 0)" not in page and "is stale and not shown" in page
    # The gen file is the stamped one but the board beside it is not the stamp's: not the reviewed board's gen.
    layout2 = tmp_path / "layout" / "c"
    _routed(layout2)
    (layout2 / "routed" / "layout.kicad_pcb").write_text("(kicad_pcb edited)\n")
    g2 = review_gen(layout2, layout2 / "routed" / "layout.kicad_pcb", tmp_path)
    assert g2["text"] is None and "so the reviewed board was not emitted from it" in g2["stale"], g2


def test_an_unfinished_route_is_checked_against_what_it_emitted_and_a_placed_board_against_its_stamp(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    _routed(layout, stamp=False, emitted=True)
    g = review_gen(layout, layout / "routed" / "layout.kicad_pcb", tmp_path)
    assert g["stale"] is None and g["record"] == f"routed/{EMITTED}" and g["text"]
    (layout / "routed" / EMITTED).unlink()
    g = review_gen(layout, layout / "routed" / "layout.kicad_pcb", tmp_path)
    assert g["text"] is None and "left no record of the gen file it wrote" in g["stale"]
    # `pcbc pcb`: the placed gen, against placed/inputs.json.
    placed = layout / "placed"
    (placed / "layout.kicad_pcb").write_text("(kicad_pcb placed)\n")
    (placed / INPUTS).write_text(json.dumps({"gen": _sha(placed / "layout.gen.py"), "placed": _sha(placed / "layout.kicad_pcb")}))
    g = review_gen(layout, placed / "layout.kicad_pcb", tmp_path)
    assert g["stale"] is None and g["path"] == "layout/b/placed/layout.gen.py" and g["stage"] == "place" and g["text"].startswith("Place(")
    (placed / "layout.gen.py").write_text("edited\n")
    assert review_gen(layout, placed / "layout.kicad_pcb", tmp_path)["text"] is None


# ------------------------------------------------------------------------------------------- the schematic's gen tab


def _sheet(layout: Path, *, stamp: bool = True) -> None:
    from pcbc.build import SCH_INPUTS

    layout.mkdir(parents=True, exist_ok=True)
    (layout / "schematic.gen.py").write_text('SchPlace("R1", at=(10, 10))\n')
    (layout / "schematic.kicad_sch").write_text("(kicad_sch)\n")
    if stamp:
        (layout / SCH_INPUTS).write_text(json.dumps({"gen": _sha(layout / "schematic.gen.py"), "sch": _sha(layout / "schematic.kicad_sch")}))


def _page(src) -> str:
    return render_html(title="b", board_mm=(1, 1), layers=2, stackup="s", pcb_name="p", source_text="", sch_svg=None, front_svg=None,
                       back_svg=None, copper_svg=None, silk_svg=None, glb_b64=None, bom_rows=[], notes=[], sources=src)


def test_the_schematic_gen_tab_is_shown_only_when_the_sch_stamp_names_it_and_the_sheet(tmp_path: Path):
    """refute2:infra 2026-10-18: the schematic.gen.py tab showed whatever lay there; a hand edit read as current."""
    from pcbc.review import review_sch_gen

    layout = tmp_path / "layout" / "b"
    _sheet(layout)
    g = review_sch_gen(layout, tmp_path)
    assert g["stale"] is None and g["text"] == 'SchPlace("R1", at=(10, 10))\n' and g["path"] == "layout/b/schematic.gen.py"
    page = _page(_review_sources(tmp_path / "b.py", layout, None))
    assert "SchPlace(&quot;R1&quot;, at=(10, 10))" in page
    assert "layout/b/schematic.gen.py: the gen file the sch stage emitted the sheet from (sha256 " in page
    # Edited by hand: named stale with both hashes, never shown.
    (layout / "schematic.gen.py").write_text('SchPlace("R1", at=(99, 10))\n')
    g = review_sch_gen(layout, tmp_path)
    assert g["text"] is None and g["stale"].startswith("layout/b/schematic.gen.py is stale and not shown: its sha256 is "), g
    page = _page(_review_sources(tmp_path / "b.py", layout, None))
    assert "(99, 10)" not in page and "is stale and not shown" in page
    # The gen file the stamp names, beside a sheet that is not the stamp's: not the sheet's gen.
    _sheet(layout)
    (layout / "schematic.kicad_sch").write_text("(kicad_sch edited)\n")
    g = review_sch_gen(layout, tmp_path)
    assert g["text"] is None and "so the sheet was not emitted from it" in g["stale"], g
    # No stamp (the last sch stage refused, or a killed one's draft): not shown.
    other = tmp_path / "layout" / "c"
    _sheet(other, stamp=False)
    g = review_sch_gen(other, tmp_path)
    assert g["text"] is None and "the sch stage left no record of it (schematic.inputs.json)" in g["stale"], g
    # Missing, with a stamp that says it was written; and missing with none: the tab's own empty sentence.
    _sheet(other)
    (other / "schematic.gen.py").unlink()
    assert "is missing: the sch stage's record" in review_sch_gen(other, tmp_path)["stale"]
    (other / "schematic.inputs.json").unlink()
    g = review_sch_gen(other, tmp_path)
    assert g["stale"] is None and g["text"] is None
    assert "No schematic.gen.py. The sch stage writes it under layout/&lt;board&gt;/." in _page(_review_sources(tmp_path / "b.py", other, None))


def test_an_unfinished_routes_board_is_the_emit_only_when_emitted_json_names_it(tmp_path: Path):
    from pcbc.review import unfinished_board_stale

    layout = tmp_path / "layout" / "b"
    _routed(layout, stamp=False, emitted=True)
    assert unfinished_board_stale(layout, tmp_path) is None
    (layout / "routed" / "layout.kicad_pcb").write_text("(kicad_pcb edited)\n")
    why = unfinished_board_stale(layout, tmp_path)
    assert why.startswith("layout/b/routed/layout.kicad_pcb is not the board the route stage emitted: its sha256 is ") and "never edited" in why, why
    (layout / "routed" / EMITTED).unlink()
    assert "wrote neither its stamp nor routed/emitted.json" in unfinished_board_stale(layout, tmp_path)


# ------------------------------------------------------------------------------------------- the sheet shown


def _built_sheet(tmp_path: Path):
    """blinky with the sheet, gen and stamp a passed sch stage leaves (no KiCad: the sheet is the emit, the gen file is
    headed by a readability line, and `_stamp_sch` writes the stage's record of both and of schematic.core.py)."""
    from conftest import copy_board_file
    from pcbc.build import _stamp_sch
    from pcbc.language import load_board
    from pcbc.sch_emit import emit_from_design

    board = copy_board_file(tmp_path / "blinky.py", Path(__file__).resolve().parent.parent / "examples" / "blinky" / "blinky.py")
    layout = tmp_path / "layout" / "blinky"
    layout.mkdir(parents=True)
    design = load_board(board)
    (layout / "schematic.kicad_sch").write_text(emit_from_design(design, title="blinky", report={}))
    (layout / "schematic.gen.py").write_text("# readability: hard 0 (the stage's score)\nSchSheet(paper='A4', wire_mm=25.4)\n")
    _stamp_sch(layout, board, design)
    return board, layout


def test_the_review_pictures_the_sheet_the_sch_stage_passed_and_says_a_core_edited_since_is_not_built(tmp_path: Path):
    """refute3:infra 2026-10-19: after a sch stage killed following a schematic.core.py edit, the Schematic tab was review's
    own drawing of the new core beside a schematic.gen.py tab of the older sheet, captioned as the file that sheet was
    emitted from, and nothing said the new core was not built. The page pictures the stage's sheet, the one its gen tab
    belongs to, and says the current core is not built; review's own drawing is shown only when no stage's sheet is."""
    from pcbc.language import load_board
    from pcbc.review import review_sch_gen, review_sheet

    board, layout = _built_sheet(tmp_path)
    built = (layout / "schematic.kicad_sch").read_bytes()
    out = layout / "review" / "schematic.kicad_sch"
    # Fresh: the stage's sheet, the same bytes review draws, scored by review.
    s = review_sheet(load_board(board), board, layout, out)
    assert s["from"] == "sch stage" and s["not_built"] is None and s["notes"] == [] and out.read_bytes() == built, s
    assert isinstance(s["readability"], list)
    assert s["caption"].startswith("layout/blinky/schematic.kicad_sch: the sheet the sch stage passed (sha256 ") and "emitted from the layout/blinky/schematic.gen.py shown in its tab" in s["caption"]
    # schematic.core.py added and not built (the sch stage that would draw it was killed): still the stage's sheet.
    (tmp_path / "schematic.core.py").write_text('SchRegion("led", title="LEDBOXTITLE", members=("R1", "D1"))\n')
    design = load_board(board)
    g = review_sch_gen(layout, tmp_path)
    assert g["stale"] is None and g["text"] is not None
    s = review_sheet(design, board, layout, out, g)
    assert s["from"] == "sch stage" and out.read_bytes() == built and b"LEDBOXTITLE" not in out.read_bytes(), s
    assert s["not_built"] == "schematic.core.py changed since the schematic was drawn (added)"
    assert s["caption"].endswith("; the current schematic.core.py is not built (schematic.core.py changed since the schematic was drawn (added))")
    assert s["notes"] == ["Schematic: the current schematic.core.py is not built: schematic.core.py changed since the schematic was drawn (added). "
                          f"The sheet shown is the last one the sch stage passed (layout/blinky/schematic.kicad_sch, sha256 {_sha(layout / 'schematic.kicad_sch')[:12]}), "
                          "drawn before; run pcbc build"], s["notes"]
    # Its readability is the stage's score of that sheet, not review's of a sheet drawn from the new core.
    assert s["readability"] == "hard 0 (the stage's score)"
    src = _review_sources(board, layout, None, None, g, s)
    assert src["schcore"][0] == ("schematic.core.py: not built (schematic.core.py changed since the schematic was drawn (added)); "
                                 "the sheet shown was drawn before it; run pcbc build"), src["schcore"]
    page = render_html(title="b", board_mm=(1, 1), layers=2, stackup="s", pcb_name="p", source_text="", sch_svg="<svg/>", front_svg=None,
                       back_svg=None, copper_svg=None, silk_svg=None, glb_b64=None, bom_rows=[], notes=s["notes"], sources=src, sch_caption=s["caption"])
    assert '<p class="hint" id="sch-from">layout/blinky/schematic.kicad_sch: the sheet the sch stage passed' in page
    assert "the current schematic.core.py is not built" in page and "the gen file the sch stage emitted the sheet from" in page
    # The stage's sheet edited by hand: no stage's sheet is on disk, so review draws the current sources and says so;
    # the gen tab, whose record names another sheet, is not shown beside it.
    (layout / "schematic.kicad_sch").write_text("(kicad_sch edited)\n")
    g = review_sch_gen(layout, tmp_path)
    s = review_sheet(design, board, layout, out, g)
    assert g["text"] is None and s["from"] == "review" and b"LEDBOXTITLE" in out.read_bytes(), s
    assert s["caption"].startswith("Drawn by review from the current sources (layout/blinky/review/schematic.kicad_sch): no sheet the sch stage passed is on disk as it wrote it")
    assert s["notes"] and s["notes"][0].startswith("Schematic: drawn by review from the current sources") and s["notes"][0].endswith("run pcbc build")
    # No record at all (`pcbc pcb`, or the first sch stage killed): review's own drawing, said to be review's.
    (layout / "schematic.inputs.json").unlink()
    s = review_sheet(design, board, layout, out)
    assert s["from"] == "review" and "(the schematic has no record of what it was drawn from" in s["caption"] and isinstance(s["readability"], list), s


def test_the_static_page_names_the_sheet_it_pictures(tmp_path: Path):
    from pcbc.review import render_static_html

    page = render_static_html(title="b", facts=[], sch_svg=None, front_svg=None, back_svg=None, silk_svg=None, copper_svg=None, stills=[],
                              bom_rows=[], notes=[], sch_caption="the sheet the sch stage passed; the current schematic.core.py is not built")
    assert '<section id="sch"><h2>Schematic</h2><p class="cap" id="sch-from">the sheet the sch stage passed; the current schematic.core.py is not built</p>' in page
