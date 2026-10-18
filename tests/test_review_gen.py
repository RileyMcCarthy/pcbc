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
