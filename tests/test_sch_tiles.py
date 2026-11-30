"""pcbc.sch_tiles: the schematic sheet cut into crops a phone reads with no JavaScript (the static review page)."""

from __future__ import annotations

from pathlib import Path

import pytest

# On a 375 px phone the static page drew the whole sheet 343 px wide: node's 1.27 mm text was about 2 CSS px tall
# (the phone-page refuter, 2026-10-10). The page runs no script, so it carries the sheet again in crops drawn at a
# readable scale (pcbc.sch_tiles). A KiCad-shaped sheet here: stroked texts (KiCad's <g class="stroked-text"> with
# its <desc>, preceded by the invisible <text> that carries the font size) and wires.


def _kicad_sheet(w: float, h: float, texts, wires=()) -> str:
    """A sheet `w` x `h` mm like KiCad's `sch export svg`: each (string, x, y) a stroked text 1.27 mm tall drawn
    left to right from (x, y) as one 1.0 x 1.27 mm box per character; each wire a two-point path."""
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{w * 10:.0f}px" height="{h * 10:.0f}px" viewBox="0 0 {w} {h}">',
           '<g style="fill:none; stroke:#006464; stroke-width:0.1524;">']
    for text, x, y in texts:
        out.append(f'<text x="{x}" y="{y}" textLength="{len(text)}" font-size="1.6933" opacity="0">{text}</text>')
        out.append(f'<g class="stroked-text"><desc>{text}</desc>')
        for k in range(len(text)):
            x0 = x + k * 1.0
            for a, b in (((x0, y), (x0 + 0.8, y)), ((x0 + 0.8, y), (x0 + 0.8, y - 1.27)), ((x0 + 0.8, y - 1.27), (x0, y - 1.27)), ((x0, y - 1.27), (x0, y))):
                out.append(f'<path d="M{a[0]:.4f} {a[1]:.4f}\nL{b[0]:.4f} {b[1]:.4f}\n" />')
        out.append("</g>")
    out.append("</g>")
    for (x0, y0), (x1, y1) in wires:
        out.append(f'<path style="stroke:#840000; stroke-width:0.1524" d="M {x0},{y0}\n{x1},{y1}\n" />')
    out.append("</svg>")
    return "\n".join(out)


def _sheet_grid_texts(w=300.0, h=200.0, step=7.3):
    """Texts all over the sheet, some long (part numbers), at positions that do not line up with any crop."""
    names = ["R1", "C_VBUS_HF", "ESP32-C3-MINI-1-N4", "GND", "B2B-XH-A(LF)(SN)", "3V3", "U4", "AP2112K-3.3TRG1"]
    out, i = [], 0
    y = 4.0
    while y < h - 2:
        x = 3.0 + (i % 5) * 1.37
        while x < w - 25:
            out.append((names[i % len(names)], round(x, 3), round(y, 3)))
            x += 23.0 + (i % 3) * 3.1
            i += 1
        y += step
    return out


def _crop_report(sheet: str):
    """(texts not whole in any crop at >= 8 px on the phone, the cut) -- pcbc's own measure of its crops."""
    from pcbc.sch_tiles import PHONE_PX, TEXT_PX, cut, sheet_texts

    c = cut(sheet)
    bad = []
    for t in sheet_texts(sheet):
        ok = False
        for _, svg, box in c.tiles:
            whole = box[0] <= t.box[0] and t.box[2] <= box[2] and box[1] <= t.box[1] and t.box[3] <= box[3]
            drawn = any((tt.text, tt.box) == (t.text, t.box) for tt in sheet_texts(svg)) if whole else False
            if drawn and t.height_mm * PHONE_PX / (box[2] - box[0]) >= TEXT_PX - 1e-6:
                ok = True
                break
        if not ok:
            bad.append(t)
    return bad, c


def test_every_text_of_a_wide_sheet_is_whole_and_readable_in_a_crop():
    sheet = _kicad_sheet(300.0, 200.0, _sheet_grid_texts())
    bad, c = _crop_report(sheet)
    assert len(c.tiles) > 4 and not c.long_texts
    assert not bad, [(t.text, t.box) for t in bad[:5]]
    # Crops carry only what reaches into them: together far less than one whole sheet per crop.
    assert sum(len(s) for _, s, _ in c.tiles) < 3 * len(sheet)
    # The overview is the sheet's own texts, unchanged, with every crop's cell labelled.
    from pcbc.sch_tiles import sheet_texts

    assert sorted((t.text, t.box) for t in sheet_texts(c.overview)) == sorted((t.text, t.box) for t in sheet_texts(sheet))
    for label, _, _ in c.tiles:
        assert f">{label}</text>" in c.overview


def test_a_wire_across_a_crop_edge_is_drawn_in_both_crops():
    from pcbc.sch_tiles import cut

    sheet = _kicad_sheet(200.0, 60.0, [("R1", 10, 10), ("R2", 180, 50)], wires=[((30.0, 30.0), (170.0, 30.0))])
    c = cut(sheet)
    assert len(c.tiles) >= 3
    with_wire = [label for label, svg, _ in c.tiles if "#840000" in svg]
    assert with_wire == [label for label, _, _ in c.tiles], with_wire  # the wire spans the sheet: every crop draws it
    assert sum("<desc>R1</desc>" in svg for _, svg, _ in c.tiles) == 1  # R1 only where it is


def test_a_sheet_the_phone_shows_readable_whole_is_not_cut():
    from pcbc.sch_tiles import cut

    c = cut(_kicad_sheet(44.0, 47.0, [("R1", 10, 10), ("LED", 30, 30)]))
    assert c.tiles == [] and abs(c.text_mm - 1.27) < 1e-3


@pytest.mark.kicad
@pytest.mark.parametrize("name", ["buck", "node"])
def test_every_text_of_a_real_example_sheet_is_whole_and_readable_in_a_crop(tmp_path, name):
    """The sheet as review draws it (pcbc's schematic, `kicad-cli sch export svg`, cropped to its content): every text
    KiCad stroked is whole in a crop where it is 8 CSS px tall on the phone, and the overview is the sheet's own
    texts, unchanged by the joining of their strokes."""
    from pcbc.fab import kicad_cli
    from pcbc.language import load_board
    from pcbc.review import _export_sch_svg, crop_svg_to_content
    from pcbc.sch_emit import emit_schematic_file
    from pcbc.sch_tiles import cut, sheet_texts

    board = Path(__file__).resolve().parents[1] / "examples" / name / f"{name}.py"
    sch = tmp_path / "schematic.kicad_sch"
    emit_schematic_file(load_board(board), sch, title=name)
    step = _export_sch_svg(kicad_cli(), sch, tmp_path / "svg")
    assert step["returncode"] == 0, step
    sheet = crop_svg_to_content(next((tmp_path / "svg").glob("*.svg")).read_text())
    bad, c = _crop_report(sheet)
    texts = sheet_texts(sheet)
    assert len(texts) > 50 and len(c.tiles) > 2 and not c.long_texts, (len(texts), len(c.tiles), c.long_texts)
    assert not bad, [(t.text, t.box) for t in bad[:5]]
    assert sorted((t.text, t.box) for t in sheet_texts(c.overview)) == sorted((t.text, t.box) for t in texts)


def test_a_path_s_extent_covers_its_arcs_and_reads_relative_steps():
    """Which crops a path goes into is its extent: an arc can bulge past its two ends (KiCad draws arcs in buck's
    sheet) and a lowercase command steps from the last point."""
    from pcbc.sch_tiles import _path_box

    x0, y0, x1, y1 = _path_box("M10 10 A5 5 0 0 1 20 10")  # a half circle from (10,10) to (20,10), radius 5
    assert x0 <= 10 and x1 >= 20 and y0 <= 5 and y1 >= 15, (x0, y0, x1, y1)
    assert _path_box("m10 10 l5 5 l5 -5 h-20 v-3") == (0.0, 7.0, 20.0, 15.0)
    assert _path_box("M 1,2\n3,4\n") == (1.0, 2.0, 3.0, 4.0)
