"""The schematic bench's failure page is written even when no picture was (a score-only failure)."""

import pcbc.sch_bench as bench


def test_the_page_is_written_when_the_run_wrote_no_picture(tmp_path, monkeypatch):
    """parts-r2: `extent_area is 966.8, worse than the saved 697.2` fails before any picture is drawn, so `out/` does
    not exist; the page writer raised FileNotFoundError and the six cases reported that instead of their scores."""
    out = tmp_path / "schematics" / "out"
    monkeypatch.setattr(bench, "OUT", out)
    bench._page([("blinky", True), ("buck", False)])
    page = (out / "index.html").read_text()
    assert "<h2>blinky</h2>" in page and "<h2>buck</h2>" in page and "Unchanged." in page
