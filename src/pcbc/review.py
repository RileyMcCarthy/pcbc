"""One-page HTML: schematic, copper SVGs, 3D GLB. No Zener, no default.net."""

from __future__ import annotations

import base64
import csv
import html
import json
import os
import re
import shutil
import subprocess
import tempfile
import webbrowser
import xml.etree.ElementTree as ET
from pathlib import Path

from .compile import compile_design
from .fab import kicad_cli
from .netcheck import KicadMissing, check_schematic
from .language import load_board
from .project import layout_dir

# The 3D viewer: three.js 0.179.1 (MIT), the subset the tab uses bundled by tools/build_three_bundle.mjs into one classic
# script that sets `window.PCBCThree`, inlined in the page (pinned, sha256-checked; its licence sits beside it).
THREE_BUNDLE = Path(__file__).resolve().parent / "share" / "vendor" / "three-0.179.1-viewer.min.js"


def three_js() -> str:
    """The vendored three.js bundle, safe inside an inline `<script>` (no `</script` in it)."""
    return THREE_BUNDLE.read_text(encoding="utf-8").replace("</script", "<\\/script")


# The 3D tab makes NO request of any kind: the model's bytes are base64 text in a non-executed `<script
# type="application/octet-stream">`, and GLTFLoader.parse() builds the scene straight from them. Nothing calls fetch,
# XHR, import() or a Worker, and window.fetch is never read or replaced: not by the viewer, and not by the bundled
# three.js either, whose loaders' network globals (fetch, createImageBitmap, Request, Headers, Response) the build binds
# to bundle-local stand-ins that throw (tools/build_three_bundle.mjs; three's ImageBitmapLoader, which the GLTF parser
# builds, used to run `typeof fetch` and so broke under a host whose fetch getter throws). Why: Claude's file pane swaps
# the page's fetch for one that posts its arguments to the parent window, and the owner's 3D tab (model-viewer, which
# loads its model with fetch(new Request(url))) showed "DataCloneError: Failed to execute 'postMessage' on 'Window':
# Request object could not be cloned." Answering that fetch from inside the page held only while the host ASSIGNED its
# shim; a host that pins or redefines fetch got the same error back, and the host's code is not ours to see. So the page
# does not depend on fetch at all. GLTFLoader.parse on a binary glTF whose one buffer is the GLB's own BIN chunk and
# which has no images reads nothing from anywhere (GLTFParser.loadBuffer returns the BIN chunk; only a `uri` buffer or
# an image goes through FileLoader / ImageBitmapLoader, i.e. fetch, which in this bundle is the stand-in that throws;
# Draco/KTX2/meshopt need decoders the page never sets, so they fail instead); KiCad's GLBs are exactly that, and one
# with images or `uri` buffers is refused with a message, not fetched. The view initialises the first time the tab is
# shown (it has no size before), renders only when the camera moves, the box resizes or the pixel ratio changes, and
# shows any failure as text in the page. (The page also names an empty `data:` icon, so a browser that opens it from a
# local web server asks for no /favicon.ico either.)
GLB_VIEWER = """
(function () {
  const glbText = document.getElementById("board-glb");
  const box = document.getElementById("board-3d");
  const status = document.getElementById("board-3d-status");
  const nojs = document.getElementById("board-3d-nojs");
  if (!glbText || !box) return;
  // Scripts run: the view's box and hint show and the note for a viewer without JavaScript goes.
  const hint = document.getElementById("board-3d-hint");
  box.hidden = false;
  if (hint) hint.hidden = false;
  if (nojs) nojs.hidden = true;
  const T = window.PCBCThree;
  let started = false, renderer = null, scene = null, camera = null, pending = 0;
  function fail(err) {
    box.dataset.state = "error";
    if (status) {
      status.textContent = "The 3D view could not be shown. " + String(err);
      status.hidden = false;
    }
  }
  function draw() { pending = 0; renderer.render(scene, camera); }
  function redraw() { if (!pending) pending = requestAnimationFrame(draw); }
  // The canvas follows the device pixel ratio: on every resize (browser zoom resizes the box too) and when the ratio
  // alone changes (the window moved to a display with another one), so the view stays sharp.
  function ratio() { return Math.min(window.devicePixelRatio || 1, 2); }
  function watchRatio() {
    window.matchMedia("(resolution: " + (window.devicePixelRatio || 1) + "dppx)").addEventListener("change", function () {
      if (fit()) redraw();
      watchRatio();
    }, { once: true });
  }
  function fit() {
    const w = box.clientWidth, h = box.clientHeight;
    if (!w || !h) return false;
    if (renderer.getPixelRatio() !== ratio()) renderer.setPixelRatio(ratio());
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    return true;
  }
  function glbBytes() {
    const raw = atob(glbText.textContent.trim());
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    const view = new DataView(bytes.buffer);
    if (bytes.length < 20 || view.getUint32(0, true) !== 0x46546C67 || view.getUint32(16, true) !== 0x4E4F534A) {
      throw new Error("the model is not a binary glTF");
    }
    const json = JSON.parse(new TextDecoder().decode(bytes.subarray(20, 20 + view.getUint32(12, true))));
    if ((json.images || []).length || (json.buffers || []).some((b, i) => i > 0 || b.uri !== undefined)) {
      throw new Error("the model refers to images or data outside the file, which this page does not load");
    }
    return bytes.buffer;
  }
  // Lighting. three's RoomEnvironment lights the board, minus its overhead (+y) area light: looking straight down, the
  // camera saw that light mirrored in every metal surface, so KiCad's grey metallic pads came out near-white, the same
  // as the silkscreen, on the top-down view where orientation marks are read. Metals also reflect the room at
  // METAL_REFLECTION of its strength (pads then read mid-grey from above and at the opening angle, as the old viewer
  // drew them), and a soft shadow under the board sets it on the ground.
  const METAL_REFLECTION = 0.65;
  function environment() {
    const room = new T.RoomEnvironment();
    room.traverse(function (o) { if (o.isMesh && o.position.y === 20 && o.scale.y < 0.2) o.visible = false; });
    const pmrem = new T.PMREMGenerator(renderer);
    const texture = pmrem.fromScene(room, 0.04).texture;
    pmrem.dispose();
    room.dispose();
    return texture;
  }
  function softenMetals(model) {
    model.traverse(function (o) {
      for (const m of o.isMesh ? [].concat(o.material) : []) {
        if (m.metalness > 0.5) {
          m.envMap = scene.environment;
          m.envMapIntensity = METAL_REFLECTION;
          m.needsUpdate = true;
        }
      }
    });
  }
  function groundShadow(size) {
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const g = c.getContext("2d");
    g.shadowColor = "rgba(0, 0, 0, 0.75)";
    g.shadowBlur = 14;
    g.shadowOffsetX = 1000;
    g.fillRect(24 - 1000, 24, 80, 80); // only its blurred shadow lands on the canvas
    const plane = new T.Mesh(new T.PlaneGeometry(size.x * 1.6, size.z * 1.6),
      new T.MeshBasicMaterial({ map: new T.CanvasTexture(c), transparent: true, depthWrite: false, toneMapped: false }));
    plane.rotation.x = -Math.PI / 2;
    plane.position.y = -size.y / 2 - size.y * 0.05;
    plane.renderOrder = -1;
    return plane;
  }
  function shown(gltf) {
    try {
      const model = gltf.scene;
      scene.add(model);
      softenMetals(model);
      const bounds = new T.Box3().setFromObject(model);
      if (bounds.isEmpty()) throw new Error("the model is empty");
      model.position.sub(bounds.getCenter(new T.Vector3()));
      scene.add(groundShadow(bounds.getSize(new T.Vector3())));
      const radius = bounds.getSize(new T.Vector3()).length() / 2;
      const half = (camera.fov * Math.PI) / 360;
      const dist = (1.1 * radius) / Math.sin(Math.min(half, Math.atan(Math.tan(half) * camera.aspect)));
      const tilt = (55 * Math.PI) / 180;
      camera.position.set(0, Math.cos(tilt) * dist, Math.sin(tilt) * dist);
      camera.near = dist / 100;
      camera.far = dist * 100;
      camera.updateProjectionMatrix();
      const controls = new T.OrbitControls(camera, renderer.domElement);
      controls.minDistance = radius * 0.3;
      controls.maxDistance = dist * 4;
      controls.update();
      controls.addEventListener("change", redraw);
      box.dataset.state = "ready";
      draw();
    } catch (err) {
      fail(err);
    }
  }
  function start() {
    started = true;
    box.dataset.state = "loading";
    try {
      if (!T) throw new Error("the bundled three.js did not load");
      const data = glbBytes();
      renderer = new T.WebGLRenderer({ antialias: true });
      renderer.setPixelRatio(ratio());
      renderer.toneMapping = T.NeutralToneMapping;
      renderer.toneMappingExposure = 0.9;
      box.appendChild(renderer.domElement);
      scene = new T.Scene();
      scene.background = new T.Color(0x0b0e0c);
      scene.environment = environment();
      camera = new T.PerspectiveCamera(30, 1, 0.001, 10);
      fit();
      watchRatio();
      new T.GLTFLoader().parse(data, "", shown, fail);
    } catch (err) {
      fail(err);
    }
  }
  new ResizeObserver(() => {
    if (!started) {
      if (box.clientWidth && box.clientHeight) start();
    } else if (renderer && fit()) {
      redraw();
    }
  }).observe(box);
})();
"""


def _kicad_3d_dir() -> Path | None:
    for key in ("KICAD10_3DMODEL_DIR", "KICAD_3DMODEL_DIR"):
        raw = os.environ.get(key)
        if raw and Path(raw).is_dir():
            return Path(raw)
    for candidate in (
        Path("/usr/share/kicad/3dmodels"),
        Path("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels"),
    ):
        if candidate.is_dir():
            return candidate
    return None


def _kicad_env() -> dict[str, str]:
    env = os.environ.copy()
    models = _kicad_3d_dir()
    if models is not None:
        env.setdefault("KICAD10_3DMODEL_DIR", str(models))
        env.setdefault("KICAD_3DMODEL_DIR", str(models))
    return env


def _run(cmd: list[str]) -> dict:
    with tempfile.TemporaryDirectory(prefix="pcbc-review-") as tmp:
        # the renders run beside the exports: a temporary directory each (`fab.kicad_env`)
        proc = subprocess.run(cmd, capture_output=True, text=True, env={**_kicad_env(), "TMPDIR": tmp})
    return {
        "cmd": cmd,
        "returncode": proc.returncode,
        "stdout": (proc.stdout or "")[-1500:],
        "stderr": (proc.stderr or "")[-1500:],
    }


def _export_svg(cli: Path, pcb: Path, out: Path, layers: str, *, mirror: bool = False) -> dict:
    cmd = [
        str(cli),
        "pcb",
        "export",
        "svg",
        "--layers",
        layers,
        "--page-size-mode",
        "2",
        "--fit-page-to-board",
        "--exclude-drawing-sheet",
        "--check-zones",
        "--mode-single",
    ]
    if mirror:
        cmd.append("--mirror")
    cmd.extend(["-o", str(out), str(pcb)])
    return _run(cmd)


def _export_glb(cli: Path, pcb: Path, out: Path) -> dict:
    cmd = [
        str(cli),
        "pcb",
        "export",
        "glb",
        "--force",
        "--subst-models",
        "--include-tracks",
        "--include-pads",
        "--include-zones",
        "--include-silkscreen",
        "--include-soldermask",
        "--no-dnp",
        "-o",
        str(out),
        str(pcb),
    ]
    models = _kicad_3d_dir()
    if models is not None:
        cmd[cmd.index("-o"):0] = ["-D", f"KICAD10_3DMODEL_DIR={models}"]
    return _run(cmd)


# Still pictures of the board for the static page (static.html), the one a viewer that runs no JavaScript can show (the
# owner's phone app showed the review with scripts off: no tab switched and the interactive view could not start).
# kicad-cli ray-traces them when the review is written; the page carries them as JPEG `data:` URIs, about 100 kB each
# at this size (a PNG of the same render is about 2.4x that, and a render is a photograph, not line art: JPEG).
# (name, caption, view arguments)
STILL_VIEWS = (
    ("top", "Top", ["--side", "top"]),
    ("bottom", "Bottom, seen from below", ["--side", "bottom"]),
    ("front-left", "Angled, from the front left", ["--side", "top", "--rotate", "-50,0,25", "--perspective"]),
    ("back-right", "Angled, from the back right", ["--side", "top", "--rotate", "-50,0,-155", "--perspective"]),
)
STILL_SIZE = (1200, 900)


def _render_still(cli: Path, pcb: Path, out: Path, view: list[str]) -> dict:
    cmd = [
        str(cli),
        "pcb",
        "render",
        *view,
        "--width",
        str(STILL_SIZE[0]),
        "--height",
        str(STILL_SIZE[1]),
        "--quality",
        "high",
        "--background",
        "opaque",
    ]
    models = _kicad_3d_dir()
    if models is not None:
        cmd.extend(["-D", f"KICAD10_3DMODEL_DIR={models}"])
    if out.exists():
        out.unlink()
    cmd.extend(["-o", str(out), str(pcb)])
    return _run(cmd)


def _render_stills(cli: Path, pcb: Path, out_dir: Path) -> tuple[list[dict], list[tuple[str, str, str]]]:
    """The still renders of STILL_VIEWS (run side by side: each is seconds of ray tracing). Returns the kicad-cli steps
    and (caption, mime, base64) for every picture that came out."""
    from concurrent.futures import ThreadPoolExecutor

    outs = [out_dir / f"render-{name}.jpg" for name, _, _ in STILL_VIEWS]
    with ThreadPoolExecutor(max_workers=len(STILL_VIEWS)) as pool:
        steps = list(pool.map(lambda job: _render_still(cli, pcb, job[0], job[1][2]), zip(outs, STILL_VIEWS)))
    stills = []
    for out, (_, caption, _), step in zip(outs, STILL_VIEWS, steps):
        if step["returncode"] == 0 and out.is_file() and out.stat().st_size > 100:
            stills.append((caption, "image/jpeg", base64.b64encode(out.read_bytes()).decode("ascii")))
    return steps, stills


def _export_sch_svg(cli: Path, sch: Path, out_dir: Path) -> dict:
    return _run(
        [
            str(cli),
            "sch",
            "export",
            "svg",
            "--exclude-drawing-sheet",
            "--no-background-color",
            "-o",
            str(out_dir),
            str(sch),
        ]
    )


_PATH_XY = re.compile(r"[ML]\s*([0-9.+-]+)\s+([0-9.+-]+)")
_ATTR_XY = re.compile(r'\bx="([0-9.+-]+)"\s+y="([0-9.+-]+)"')


def crop_svg_to_content(svg: str, *, pad_mm: float = 10.0, px_per_mm: float = 10.0) -> str:
    xs: list[float] = []
    ys: list[float] = []
    for m in _PATH_XY.finditer(svg):
        x, y = float(m.group(1)), float(m.group(2))
        if 2.0 < x < 2000 and 2.0 < y < 2000:
            xs.append(x)
            ys.append(y)
    for m in _ATTR_XY.finditer(svg):
        x, y = float(m.group(1)), float(m.group(2))
        if 2.0 < x < 2000 and 2.0 < y < 2000:
            xs.append(x)
            ys.append(y)
    if len(xs) < 4:
        return svg
    x0, y0 = min(xs) - pad_mm, min(ys) - pad_mm
    x1, y1 = max(xs) + pad_mm, max(ys) + pad_mm
    w, h = max(x1 - x0, 20.0), max(y1 - y0, 20.0)
    out = re.sub(r'viewBox="[^"]+"', f'viewBox="{x0:.3f} {y0:.3f} {w:.3f} {h:.3f}"', svg, count=1)
    out = re.sub(r'\bwidth="[^"]+"', f'width="{w * px_per_mm:.0f}px"', out, count=1)
    out = re.sub(r'\bheight="[^"]+"', f'height="{h * px_per_mm:.0f}px"', out, count=1)
    return out


def _shown(path: Path | str, base: Path) -> str:
    """`path` as the pages print it: relative to the board.py directory (the pages are read on another machine, a
    phone among them, where this machine's absolute paths mean nothing). A path outside it is printed whole."""
    path, base = Path(path), Path(base)
    try:
        return path.resolve().relative_to(base.resolve()).as_posix()
    except ValueError:
        return str(path)


# The width every static-page picture states in its own `width`/`height` attributes: the content width of a 375 px
# phone (16 px of padding either side). The page's CSS draws each picture the width of its column (the attributes give
# the box its aspect ratio before the picture decodes); a viewer that applies no CSS draws it at this size, which fits
# that phone, instead of at the picture's natural size (a sheet is 1431 px wide and more).
PICTURE_ATTR_WIDTH = 343


def _svg_aspect(svg: str) -> float | None:
    """height / width of an SVG: its viewBox, else its width and height attributes."""
    m = re.search(r'viewBox="\s*[-0-9.eE+]+[\s,]+[-0-9.eE+]+[\s,]+([0-9.eE+]+)[\s,]+([0-9.eE+]+)\s*"', svg)
    if m and float(m.group(1)) > 0:
        return float(m.group(2)) / float(m.group(1))
    w = re.search(r'<svg\b[^>]*\swidth="([0-9.]+)', svg)
    h = re.search(r'<svg\b[^>]*\sheight="([0-9.]+)', svg)
    if w and h and float(w.group(1)) > 0:
        return float(h.group(1)) / float(w.group(1))
    return None


def _size_attrs(aspect: float | None) -> str:
    if not aspect:
        return ""
    return f' width="{PICTURE_ATTR_WIDTH}" height="{max(1, round(PICTURE_ATTR_WIDTH * aspect))}"'


def inner_layers(layers: int) -> list[str]:
    """The inner copper layers of a `layers`-layer board, in KiCad's names (In1.Cu ... In{n-2}.Cu)."""
    return [f"In{k}.Cu" for k in range(1, max(layers - 1, 1))]


# The board each fresh stage leaves, most finished first: `build.stale_reason`'s stage -> the file.
_STAGE_PCB = {"fab": "fab/layout.kicad_pcb", "route": "routed/layout.kicad_pcb", "place": "placed/layout.kicad_pcb", "sch": "seed/layout.kicad_pcb", "seed": "seed/layout.kicad_pcb"}


def _best_pcb(layout: Path, stage: str | None) -> Path | None:
    """The board of the last stage whose stamp matches (`build.stale_reason`), never a board by its
    presence alone: until the fifth review a hand-edited `fab/layout.kicad_pcb` the build called stale
    was the one review read, plotted and called "KiCad DRC clean ... as board.py says"."""
    rel = _STAGE_PCB.get(stage or "")
    if rel is None:
        return None
    p = layout / rel
    return p if p.exists() else None


def _has_copper(pcb: Path) -> bool:
    text = pcb.read_text()
    return "\n\t(segment" in text or "\n\t(zone" in text


def _copper_gate(design, pcb: Path, stage: str | None, stale: str | None) -> dict | None:
    """`netcheck.check_copper` on the reviewed board, run once for the copper note and the static page's net and DRC
    counts: for a fresh routed or fab board, and for the board an unfinished route emitted (its open nets are the point).
    None where the review does not judge copper (stale outputs, nothing routed); {"error": ...} without kicad-cli."""
    unfinished = bool(stale and "unfinished" in stale)
    if (stale and not unfinished) or (not unfinished and stage not in ("route", "fab")) or not _has_copper(pcb):
        return None
    from .netcheck import check_copper

    try:
        return check_copper(design, pcb, refill=False)
    except KicadMissing as exc:
        return {"error": str(exc)}


def _copper_note(design, pcb: Path, stage: str | None = None, stale: str | None = None, gate: dict | None = None) -> str:
    if stale and "unfinished" in stale:
        return "Copper: the route stopped unfinished and wrote no stamp. This picture is the board it emitted; it is not a finished build."
    if stale:
        return f"Copper: not judged — the build's outputs are stale ({stale}); run pcbc build."
    if stage not in ("route", "fab"):
        return "Copper: not routed yet (pcbc build routes it and judges it)."
    text = pcb.read_text()
    if "\n\t(segment" not in text and "\n\t(zone" not in text:
        return "Copper: not routed yet (pcbc build routes it and judges it)."
    if gate is None:
        gate = _copper_gate(design, pcb, stage, stale)
    if gate is None or "error" in gate:
        return f"Copper: unchecked ({(gate or {}).get('error', 'kicad-cli')})."
    n_seg = text.count("\n\t(segment")
    n_via = text.count("\n\t(via")
    if gate["ok"]:
        return f"Copper: {n_seg} tracks, {n_via} vias; KiCad DRC clean, nothing unconnected, pads bound as board.py says."
    return f"COPPER FAILS the gate ({len(gate['fails'])}): " + "; ".join(gate["fails"][:5])


def _outline_mm(pcb, job) -> tuple[float, float, str]:
    """(width, height, "declared" | "derived") of the outline the emitted board carries on Edge.Cuts: the review reads the
    board, not a recompile, which cannot know a derived outline (docs/board-outline.md B.4)."""
    from .sexp import edge_outline

    rect = None
    try:
        rect = edge_outline(Path(pcb).read_text())
    except OSError:
        rect = None
    rect = rect or job.outline
    if rect is None:
        return (0.0, 0.0, job.outline_source)
    return (round(rect[2] - rect[0], 4), round(rect[3] - rect[1], 4), job.outline_source)


# The page's views: (section id, tab name). The first is shown when the page opens.
# The last four are the files beside the pictures: schematic.core.py and the sch stage's schematic.gen.py,
# then layout.core.py and the gen file the reviewed board was emitted from (`review_gen`): routed/layout.gen.py
# after `pcbc build`, placed/layout.gen.py after `pcbc pcb`; the tab is named by the one shown. board.py stays the
# circuit.
TABS = (
    ("sch", "Schematic"),
    ("front", "Front copper"),
    ("silk", "Silkscreen"),
    ("back", "Back copper"),
    ("both", "Both layers"),
    ("three", "3D"),
    ("bom", "BOM"),
    ("src", "board.py"),
    ("schcore", "schematic.core.py"),
    ("schgen", "schematic.gen.py"),
    ("placecore", "layout.core.py"),
    ("placegen", "layout.gen.py"),
)
# (section id, empty-state sentence) for the four source tabs `sources` fills. board.py is `source_text`.
_SOURCE_EMPTY = {
    "schcore": "No schematic.core.py beside the board. The sheet is the auto-layout.",
    "schgen": "No schematic.gen.py. The sch stage writes it under layout/<board>/.",
    "placecore": "No layout.core.py beside the board.",
    "placegen": "No layout.gen.py: pcbc pcb writes placed/layout.gen.py, pcbc build writes routed/layout.gen.py.",
}


def render_html(
    *,
    title: str,
    board_mm: tuple[float, float],
    layers: int,
    stackup: str,
    pcb_name: str,
    source_text: str | None,
    sch_svg: str | None,
    front_svg: str | None,
    back_svg: str | None,
    copper_svg: str | None,
    silk_svg: str | None,
    glb_b64: str | None,
    bom_rows: list[list[str]],
    notes: list[str],
    sources: dict[str, tuple] | None = None,
    bodies: tuple[str, bool] | None = None,
    inner_svgs: list[tuple[str, str | None]] | None = None,
    sch_caption: str | None = None,
) -> str:
    """The full review page (index.html): tabs, the schematic's zoom and drag, the interactive 3D view. A viewer that
    runs no JavaScript still switches its tabs (CSS) and gets a plain schematic; static.html (`render_static_html`) is
    the page made for such a viewer."""

    def panel_svg(svg: str | None, empty: str) -> str:
        if svg:
            return f'<div class="plot">{svg}</div>'
        return f'<p class="empty">{html.escape(empty)}</p>'

    def src_block(text: str | None, missing: str, where: str = "") -> str:
        cap = f'<p class="hint">{html.escape(where)}</p>' if where else ""
        body = (
            f'<pre class="src">{html.escape(text)}</pre>'
            if text is not None
            else f'<p class="empty">{html.escape(missing)}</p>'
        )
        return cap + body

    src_block_board = src_block(source_text, "No board.py")
    files = sources or {}
    source_sections = []
    labels: dict[str, str] = {}
    for key, missing in _SOURCE_EMPTY.items():
        # (where, text) or (where, text, why it is not shown, tab label): a stale gen file is named, not shown.
        where, text, *more = files.get(key, ("", None))
        if more and more[0]:
            missing = more[0]
        if len(more) > 1 and more[1]:
            labels[key] = more[1]
        source_sections.append(f'<section id="{key}">{src_block(text, missing, where)}</section>')
    source_sections = "\n".join(source_sections)
    # Without JavaScript the schematic is a plain picture the width of the screen (the phone's own pinch zoom and scroll
    # work on it); the script turns it into the zoom-and-drag view, shows its buttons and its hint.
    sch_block = (
        '<div class="plot sch" id="sch-view">'
        '<div class="sch-tools" hidden>'
        '<button type="button" id="sch-out" title="Zoom out">−</button>'
        '<button type="button" id="sch-fit" title="Show the whole sheet">Fit</button>'
        '<button type="button" id="sch-in" title="Zoom in">+</button>'
        "</div>"
        f'<div class="sch-stage" id="sch-stage">{sch_svg}</div>'
        '<p class="sch-hint" hidden>Scroll to zoom. Drag to move.</p>'
        "</div>"
        '<p class="hint" id="sch-nojs">Without JavaScript this sheet does not zoom. static.html, written beside this page, '
        "shows it again in crops a phone can read.</p>"
        if sch_svg
        else '<p class="hint">No schematic SVG. kicad-cli sch export svg failed.</p>'
    )
    # Which sheet the tab pictures (`review_sheet`): the sch stage's, or review's own drawing, and a core not built.
    if sch_caption:
        sch_block = f'<p class="hint" id="sch-from">{html.escape(sch_caption)}</p>' + sch_block
    # Without JavaScript the 3D tab says where the board's pictures are instead of showing an empty box; the viewer
    # script shows its box and hint and hides this note.
    nojs_3d = (
        '<p class="hint" id="board-3d-nojs">The interactive 3D view needs JavaScript, which this viewer does not run. '
        "static.html, written beside this page, shows the board in still renders.</p>"
    )
    glb_block = (
        f"""<script type="application/octet-stream" id="board-glb">{glb_b64}</script>
        <div id="board-3d" class="viewer3d" data-state="idle" hidden></div>
        <p class="viewer-error" id="board-3d-status" role="status" hidden></p>
        <p class="hint" id="board-3d-hint" hidden>Drag to orbit, right-drag to pan, scroll to zoom.</p>
        {nojs_3d}"""
        if glb_b64
        else '<p class="empty">GLB export failed. 2D copper still reviews routing.</p>'
    )
    if bodies is not None:
        glb_block = (
            f'<p class="{"viewer-error" if bodies[1] else "hint"}" id="board-3d-bodies">3D bodies: {html.escape(bodies[0])}</p>'
            + glb_block
        )
    if bom_rows:
        head, *body = bom_rows
        th = "".join(f"<th>{html.escape(c)}</th>" for c in head)
        trs = []
        for row in body:
            tds = "".join(f"<td>{html.escape(c)}</td>" for c in row)
            trs.append(f"<tr>{tds}</tr>")
        bom_html = f'<div class="table-wrap"><table><thead><tr>{th}</tr></thead><tbody>{"".join(trs)}</tbody></table></div>'
    else:
        bom_html = '<p class="empty">No fab/bom.csv yet. Run pcbc build first.</p>'
    notes_html = "".join(f"<li>{html.escape(n)}</li>" for n in notes) or "<li>No extra notes.</li>"
    # The tabs work without JavaScript: one radio button per view (visually hidden, still focusable, arrow keys move
    # between them), a <label> for each in the nav, and CSS that shows the section whose radio is checked. Tapping a
    # label checks its radio natively, with no script and no change of URL fragment. The owner's phone app showed the
    # page with scripts off and the old script-only tabs stayed on the schematic.
    # Inner copper (a 4-layer board's planes) gets a tab each, after the back copper.
    inner = [(f"in{k}", layer, svg) for k, (layer, svg) in enumerate(inner_svgs or [], start=1)]
    at = [k for k, _ in TABS].index("back") + 1
    tabs = [(key, labels.get(key, name)) for key, name in [*TABS[:at], *[(key, layer) for key, layer, _ in inner], *TABS[at:]]]
    inner_sections = "".join(
        f'<section id="{key}">{panel_svg(svg, f"{layer} SVG missing — kicad-cli pcb export svg failed.")}</section>' for key, layer, svg in inner
    )
    tab_state = "".join(
        f'<input type="radio" class="tab-state" name="view" id="tab-{key}" autocomplete="off"{" checked" if i == 0 else ""}/>'
        for i, (key, _) in enumerate(tabs)
    )
    tab_labels = "".join(f'<label for="tab-{key}" data-tab="{key}">{html.escape(name)}</label>' for key, name in tabs)
    tab_css = "\n".join(
        f'  #tab-{key}:checked ~ #{key} {{ display: block; }}\n'
        f'  #tab-{key}:checked ~ nav label[for="tab-{key}"] {{ color: var(--bg); background: var(--accent); border-color: var(--accent); }}\n'
        f'  #tab-{key}:focus-visible ~ nav label[for="tab-{key}"] {{ outline: 2px solid var(--ink); outline-offset: 2px; }}'
        for key, _ in tabs
    )

    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<link rel="icon" href="data:,"/>
<title>{html.escape(title)} — pcbc review</title>
<style>
  :root {{
    --bg: #10140f;
    --panel: #181e16;
    --ink: #e7eee2;
    --muted: #8ea382;
    --line: #2a3626;
    --accent: #d4893a;
  }}
  * {{ box-sizing: border-box; }}
  html, body {{ margin: 0; background: var(--bg); color: var(--ink);
    font: 15px/1.45 ui-sans-serif, system-ui, sans-serif; }}
  [hidden] {{ display: none !important; }}
  header {{
    padding: 18px 22px 10px;
    border-bottom: 1px solid var(--line);
    display: flex; justify-content: space-between; gap: 16px; flex-wrap: wrap;
  }}
  header > div {{ min-width: 0; max-width: 100%; }}
  header h1 {{ margin: 0; font-size: 20px; letter-spacing: .02em; overflow-wrap: anywhere; }}
  header p {{ margin: 4px 0 0; color: var(--muted); }}
  .meta {{ color: var(--muted); font-family: ui-monospace, Menlo, monospace; font-size: 12px; overflow-wrap: anywhere; }}
  .tab-state {{
    position: fixed; top: 0; left: 0; width: 1px; height: 1px; margin: 0;
    opacity: 0; pointer-events: none;
  }}
  nav {{
    display: flex; gap: 6px; padding: 10px 22px; position: sticky; top: 0;
    background: #10140fee; border-bottom: 1px solid var(--line); z-index: 2; flex-wrap: wrap;
  }}
  nav label {{
    background: transparent; color: var(--muted); border: 1px solid var(--line);
    border-radius: 999px; padding: 6px 14px; cursor: pointer; font: inherit;
    user-select: none; -webkit-user-select: none;
  }}
  section {{ display: none; padding: 18px 22px 40px; }}
{tab_css}
  .plot {{
    background: #0b0e0c; border: 1px solid var(--line); border-radius: 10px;
    overflow: auto; max-height: 78vh; padding: 8px;
  }}
  .plot svg {{ display: block; width: 100%; height: auto; }}
  .plot.sch {{ background: #f4f0e4; max-height: none; padding: 0; position: relative; }}
  .plot.sch.zoomable {{ height: 78vh; overflow: auto; cursor: grab; touch-action: none; }}
  .plot.sch.grabbing {{ cursor: grabbing; }}
  .plot.sch.zoomable .sch-stage {{
    min-width: 100%; min-height: 100%;
    display: flex; align-items: center; justify-content: center;
  }}
  .plot.sch.zoomable svg {{ width: 100%; height: 100%; max-width: none; flex: none; }}
  .sch-tools {{
    position: absolute; top: 8px; right: 8px; display: flex; gap: 6px; z-index: 1;
  }}
  .sch-tools button {{
    background: #181e16; color: var(--ink); border: 1px solid var(--line);
    border-radius: 8px; padding: 4px 10px; cursor: pointer; font: inherit;
  }}
  .sch-hint {{
    position: absolute; left: 10px; bottom: 8px; margin: 0;
    color: #5c6b56; font-size: 12px; pointer-events: none;
  }}
  .src {{
    background: var(--panel); border: 1px solid var(--line); border-radius: 10px;
    padding: 14px; overflow: auto; max-height: 78vh; font: 12px/1.4 ui-monospace, Menlo, monospace;
    white-space: pre; color: #d5e4cc;
  }}
  .hint, .empty {{ color: var(--muted); }}
  .viewer3d {{ width: 100%; height: min(72vh, 720px); background: #0b0e0c; border: 1px solid var(--line);
    border-radius: 10px; overflow: hidden; }}
  .viewer3d canvas {{ display: block; width: 100%; height: 100%; }}
  .viewer-error {{ color: var(--accent); font-family: ui-monospace, Menlo, monospace; font-size: 13px; }}
  .table-wrap {{ overflow-x: auto; }}
  table {{ border-collapse: collapse; width: 100%; font-size: 13px; }}
  th, td {{ border-bottom: 1px solid var(--line); text-align: left; padding: 6px 8px;
    font-family: ui-monospace, Menlo, monospace; }}
  th {{ color: var(--accent); font-weight: 600; }}
  ul {{ color: var(--muted); }}
  @media (max-width: 600px) {{
    header {{ padding: 14px 16px 8px; }}
    nav {{ padding: 8px 16px; gap: 5px; }}
    nav label {{ padding: 5px 11px; }}
    section {{ padding: 14px 16px 32px; }}
  }}
</style>
</head>
<body>
<header>
  <div>
    <h1>{html.escape(title)}</h1>
    <p>Schematic · layout · 3D — KiCad exports, one page.</p>
  </div>
  <div class="meta">
    {board_mm[0]:g}×{board_mm[1]:g} mm{(" (" + board_mm[2] + ")") if len(board_mm) > 2 else ""} · {layers}L · {html.escape(stackup)}<br/>
    {html.escape(pcb_name)}
  </div>
</header>
{tab_state}
<nav aria-label="Views">{tab_labels}</nav>
<section id="sch">{sch_block}</section>
<section id="front">{panel_svg(front_svg, "Front SVG missing — kicad-cli pcb export svg failed.")}</section>
<section id="silk">{panel_svg(silk_svg, "Silk SVG missing.")}</section>
<section id="back">{panel_svg(back_svg, "Back SVG missing.")}</section>
{inner_sections}
<section id="both">{panel_svg(copper_svg, "Combined copper SVG missing.")}</section>
<section id="three">{glb_block}</section>
<section id="bom">
  {bom_html}
  <h3>Notes</h3>
  <ul>{notes_html}</ul>
</section>
<section id="src">{src_block_board}</section>
{source_sections}
{("<script>" + three_js() + "</script>" + chr(10) + "<script>" + GLB_VIEWER + "</script>") if glb_b64 else ""}
<script>
  // The tabs need no script (radio buttons and CSS above). The script adds the schematic's zoom and drag.
  const schView = document.getElementById("sch-view");
  const schStage = document.getElementById("sch-stage");
  const schSvg = schView && schView.querySelector("svg");
  if (schView && schStage && schSvg) {{
    const schNoJs = document.getElementById("sch-nojs");
    if (schNoJs) schNoJs.hidden = true;
    schView.classList.add("zoomable");
    schView.querySelectorAll(".sch-tools, .sch-hint").forEach((el) => {{ el.hidden = false; }});
    let scale = 1;
    const vb = schSvg.viewBox.baseVal;
    const aspect = vb.width / vb.height || 1;
    function fitted() {{
      const bw = schView.clientWidth;
      const bh = schView.clientHeight;
      if (!bw || !bh) return null;
      let w = bw, h = w / aspect;
      if (h > bh) {{ h = bh; w = h * aspect; }}
      return {{ w, h }};
    }}
    function layout() {{
      const f = fitted();
      if (!f) return;
      const w = f.w * scale, h = f.h * scale;
      schSvg.style.width = w + "px";
      schSvg.style.height = h + "px";
      if (scale === 1) {{
        schStage.style.width = "100%";
        schStage.style.height = "100%";
      }} else {{
        schStage.style.width = w + "px";
        schStage.style.height = h + "px";
      }}
    }}
    function zoomAt(next, clientX, clientY) {{
      const prev = scale;
      scale = Math.min(8, Math.max(1, next));
      const rect = schView.getBoundingClientRect();
      const ox = schView.scrollLeft + (clientX - rect.left);
      const oy = schView.scrollTop + (clientY - rect.top);
      layout();
      const k = scale / prev;
      schView.scrollLeft = ox * k - (clientX - rect.left);
      schView.scrollTop = oy * k - (clientY - rect.top);
    }}
    layout();
    // A hidden tab has no size, so a resize while it is hidden must not be written down. Showing it
    // again is the radio's change event, and by then the section already has its box: buck came back
    // 1px wide when the fit waited for a later frame that never arrived. Fit on the change itself.
    function relayout() {{
      if (scale !== 1) return;
      if (!document.getElementById("tab-sch").checked) return;
      if (!fitted()) return;
      layout();
    }}
    new ResizeObserver(() => relayout()).observe(schView);
    document.getElementById("tab-sch").addEventListener("change", () => relayout());
    window.addEventListener("resize", () => relayout());
    schView.addEventListener("wheel", (e) => {{
      e.preventDefault();
      zoomAt(scale * (e.deltaY < 0 ? 1.12 : 1 / 1.12), e.clientX, e.clientY);
    }}, {{ passive: false }});
    let drag = null;
    schView.addEventListener("pointerdown", (e) => {{
      if (e.target.closest(".sch-tools")) return;
      e.preventDefault();
      drag = {{ x: e.clientX, y: e.clientY, sl: schView.scrollLeft, st: schView.scrollTop }};
      schView.setPointerCapture(e.pointerId);
      schView.classList.add("grabbing");
    }});
    schView.addEventListener("pointermove", (e) => {{
      if (!drag) return;
      e.preventDefault();
      schView.scrollLeft = drag.sl - (e.clientX - drag.x);
      schView.scrollTop = drag.st - (e.clientY - drag.y);
    }});
    function endDrag() {{ drag = null; schView.classList.remove("grabbing"); }}
    schView.addEventListener("pointerup", endDrag);
    schView.addEventListener("pointercancel", endDrag);
    document.getElementById("sch-in").addEventListener("click", () => zoomAt(scale * 1.25, schView.getBoundingClientRect().left + schView.clientWidth / 2, schView.getBoundingClientRect().top + schView.clientHeight / 2));
    document.getElementById("sch-out").addEventListener("click", () => zoomAt(scale / 1.25, schView.getBoundingClientRect().left + schView.clientWidth / 2, schView.getBoundingClientRect().top + schView.clientHeight / 2));
    document.getElementById("sch-fit").addEventListener("click", () => {{
      scale = 1;
      layout();
      schView.scrollLeft = 0;
      schView.scrollTop = 0;
    }});
  }}
</script>
</body>
</html>
"""


# ------------------------------------------------------------------------------------------------ the static page
# static.html, written beside index.html by every review: the review as pictures, for a viewer that runs no JavaScript
# (the owner's phone app showed index.html with scripts off and stayed on the schematic). It has no <script> at all, makes
# no request (its own Content-Security-Policy is default-src 'none' with img-src data:), and is one file that reads top
# to bottom on a 375 px screen with the phone's own pinch zoom: a status header, then the schematic, the copper, the
# silkscreen, four 3D renders and the BOM. index.html stays the full, interactive page.
#
# Pictures, chosen by measurement (2026-10-09, the five example boards): the schematic and the board plots are KiCad's
# own SVGs, carried as `data:image/svg+xml` in an <img>. They are line art, and an SVG stays sharp at any pinch zoom
# (Chrome redraws it at the zoomed scale); a PNG is sharp only up to the zoom it was drawn for. Against a PNG drawn for
# 4x zoom on a 375 px, DPR 3 phone (4116 px wide): node's front copper is 119 kB as SVG and 432 kB as PNG, its combined
# copper 60 kB against 231 kB; its schematic is 936 kB as SVG and 608 kB as PNG (ds2's 491 kB against 278 kB), and that
# PNG blurs past 4x where a sheet's 1.27 mm text is still small, so the SVG it is. KiCad writes text as strokes: the SVGs
# name no font and refer to nothing outside themselves (`static_page_problems` holds every page to that), and an SVG in
# an <img> runs no script and loads nothing by the browser's own rules. The 3D views are ray-traced photographs
# (`STILL_VIEWS`): JPEG.

STATIC_SECTIONS = (
    ("sch", "Schematic"),
    ("front", "Front copper"),
    ("back", "Back copper"),
    ("silk", "Silkscreen"),
    ("both", "Both layers"),
    ("three", "3D"),
    ("bom", "BOM"),
)
# The pictures each section of a complete static page carries.
STATIC_PICTURES = {"sch": 1, "front": 1, "back": 1, "silk": 1, "both": 1, "three": len(STILL_VIEWS)}
STATIC_CSP = "default-src 'none'; img-src data:; style-src 'unsafe-inline'"


def _static_sheet(sch_svg: str | None, pic) -> str:
    """The static page's schematic: the whole sheet with the crops marked on it, then the crops (`sch_tiles`), each a
    picture of its own. A sheet the phone shows readable whole is not cut."""
    from .sch_tiles import TEXT_PX, cut

    missing = "No schematic: kicad-cli sch export svg failed."
    if not sch_svg or _svg_refs(sch_svg):
        return pic(sch_svg, "Schematic", missing, "sch")
    try:
        c = cut(sch_svg)
    except (ValueError, ET.ParseError) as exc:
        return f'<p class="cap">The sheet could not be cut into crops ({html.escape(str(exc))}).</p>' + pic(sch_svg, "Schematic", missing, "sch")
    if not c.tiles:
        px = 341.0 / max(c.tile_mm[0], 1e-9) * c.text_mm
        return (f'<p class="cap">The whole sheet: the width of a 375 px phone, its {c.text_mm:.2f} mm text is {px:.1f} CSS px tall.</p>'
                + pic(c.overview, "Schematic", missing, "sch"))
    labels = [label for label, _, _ in c.tiles]
    cap = (f'<p class="cap">The whole sheet, then the sheet in {len(labels)} crops ({labels[0]} to {labels[-1]}, outlined on it), each '
           f"drawn so its {c.text_mm:.2f} mm text is {TEXT_PX:g} CSS px tall on a 375 px phone. Neighbouring crops overlap by "
           f"{c.overlap_mm[0]:.1f} mm across and {c.overlap_mm[1]:.1f} mm down, so each text is whole in at least one.</p>")
    if c.long_texts:
        cap += f'<p class="cap">Longer than that overlap, so a crop may cut them: {html.escape(", ".join(sorted(set(c.long_texts))))}.</p>'
    links = " ".join(f'<a href="#sch-{label}">{label}</a>' for label in labels)
    tiles = "".join(
        f'<figure class="pic sch tile" id="sch-{label}"><img src="{_svg_uri(svg)}"{_size_attrs(_svg_aspect(svg))} '
        f'alt="Schematic, crop {label}"/><figcaption>{label}</figcaption></figure>'
        for label, svg, _ in c.tiles
    )
    return (cap + pic(c.overview, "Schematic, the whole sheet with its crops outlined", missing, "sch")
            + f'<p class="toc crops">Crops: {links}</p><div class="tiles">{tiles}</div>')


def _jpeg_aspect(b64: str) -> float | None:
    """height / width of a base64 JPEG, read from its start-of-frame marker."""
    import struct

    data = base64.b64decode(b64)
    i = 2
    while i + 9 < len(data):
        if data[i] != 0xFF:
            return None
        marker, length = data[i + 1], struct.unpack(">H", data[i + 2 : i + 4])[0]
        if marker in (0xC0, 0xC1, 0xC2):
            h, w = struct.unpack(">HH", data[i + 5 : i + 9])
            return h / w if w else None
        i += 2 + length
    return None


def _svg_uri(svg: str) -> str:
    return "data:image/svg+xml;base64," + base64.b64encode(svg.encode("utf-8")).decode("ascii")


def render_static_html(
    *,
    title: str,
    facts: list[tuple[str, str, bool]],
    sch_svg: str | None,
    front_svg: str | None,
    back_svg: str | None,
    silk_svg: str | None,
    copper_svg: str | None,
    stills: list[tuple[str, str, str]],
    bom_rows: list[list[str]],
    notes: list[str],
    bodies: tuple[str, bool] | None = None,
    inner: list[tuple[str, str | None]] | None = None,
    sch_caption: str | None = None,
) -> str:
    """The static review page (see above). `facts` are the header's (label, value, is_bad) lines; `stills` are
    (caption, mime, base64) 3D renders; `inner` is (layer, svg) for each inner copper layer, a section each."""

    def pic(svg: str | None, alt: str, missing: str, cls: str = "") -> str:
        if not svg or _svg_refs(svg):
            why = missing if not svg else f"{missing} (its SVG refers to something outside itself: {', '.join(_svg_refs(svg)[:3])})"
            return f'<p class="empty">{html.escape(why)}</p>'
        return (f'<figure class="pic{(" " + cls) if cls else ""}"><img src="{_svg_uri(svg)}"{_size_attrs(_svg_aspect(svg))}'
                f' alt="{html.escape(alt)}"/></figure>')

    facts_html = "".join(
        ('<div class="bad">' if bad else "<div>") + f"<dt>{html.escape(k)}</dt><dd>{html.escape(v)}</dd></div>"
        for k, v, bad in facts
    )
    sch_html = _static_sheet(sch_svg, pic)
    sch_cap = f'<p class="cap" id="sch-from">{html.escape(sch_caption)}</p>' if sch_caption else ""
    inner_secs = [(f"in{k}", layer, svg) for k, (layer, svg) in enumerate(inner or [], start=1)]
    sections = list(STATIC_SECTIONS)
    at = [k for k, _ in sections].index("back") + 1
    sections[at:at] = [(key, layer) for key, layer, _ in inner_secs]
    toc = " · ".join(f'<a href="#{key}">{html.escape(name)}</a>' for key, name in sections)
    inner_html = "".join(
        f'<section id="{key}"><h2>Inner copper {html.escape(layer)}</h2>'
        + pic(svg, f"Inner copper {layer}", f"No {layer} picture: kicad-cli pcb export svg failed.") + "</section>\n"
        for key, layer, svg in inner_secs
    )
    shots = "".join(
        f'<figure class="pic shot"><img src="data:{mime};base64,{b64}"{_size_attrs(_jpeg_aspect(b64))} alt="{html.escape(caption)}: 3D render of the board"/>'
        f"<figcaption>{html.escape(caption)}</figcaption></figure>"
        for caption, mime, b64 in stills
    )
    three = (
        f'<p class="cap">kicad-cli pcb render, made when this page was written.</p><div class="shots">{shots}</div>'
        if shots
        else '<p class="empty">No 3D renders: kicad-cli pcb render made no picture (see report.json).</p>'
    )
    if bodies is not None:
        three = f'<p class="{"bad" if bodies[1] else "cap"}" id="bodies">3D bodies: {html.escape(bodies[0])}</p>' + three
    if bom_rows:
        head, *body = bom_rows
        th = "".join(f"<th>{html.escape(c)}</th>" for c in head)
        # A cell breaks only between words, and after the commas of a designator list ("C_IN1,C_IN2"), never inside
        # a part number or a footprint name; the table scrolls sideways inside its own box when it is wider.
        trs = "".join("<tr>" + "".join(f"<td>{html.escape(c).replace(',', ',<wbr>')}</td>" for c in row) + "</tr>" for row in body)
        bom = f'<div class="table-wrap"><table><thead><tr>{th}</tr></thead><tbody>{trs}</tbody></table></div>'
    else:
        bom = '<p class="empty">No BOM: the fab package is not fresh (pcbc build writes fab/bom.csv).</p>'
    notes_html = "".join(f"<li>{html.escape(n)}</li>" for n in notes)
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<meta http-equiv="Content-Security-Policy" content="{STATIC_CSP}"/>
<title>{html.escape(title)} — pcbc review (static)</title>
<style>
  :root {{ --bg: #10140f; --panel: #181e16; --ink: #e7eee2; --muted: #8ea382; --line: #2a3626; --accent: #d4893a; --bad: #e8735a; }}
  * {{ box-sizing: border-box; }}
  html {{ -webkit-text-size-adjust: 100%; text-size-adjust: 100%; }}
  body {{ margin: 0; background: var(--bg); color: var(--ink); font: 15px/1.45 ui-sans-serif, system-ui, sans-serif;
    overflow-wrap: anywhere; }}
  header, section {{ padding: 16px; border-bottom: 1px solid var(--line); max-width: 1100px; margin: 0 auto; }}
  h1 {{ margin: 0; font-size: 21px; }}
  h2 {{ margin: 0 0 10px; font-size: 17px; color: var(--accent); }}
  .sub, .cap, .empty {{ color: var(--muted); margin: 4px 0 10px; }}
  dl {{ margin: 10px 0; display: grid; grid-template-columns: 1fr; gap: 4px; }}
  dl div {{ display: grid; grid-template-columns: 7.5em minmax(0, 1fr); gap: 8px; }}
  dt {{ color: var(--muted); }}
  dd {{ margin: 0; font-family: ui-monospace, Menlo, monospace; font-size: 13px; }}
  dl div.bad dd, p.bad {{ color: var(--bad); }}
  .toc {{ font-size: 14px; }}
  .toc a {{ color: var(--accent); }}
  figure {{ margin: 0 0 12px; }}
  .pic img {{ display: block; width: 100%; height: auto; max-height: 88vh; object-fit: contain; background: #0b0e0c;
    border: 1px solid var(--line); border-radius: 8px; }}
  .pic.sch img {{ background: #f4f0e4; }}
  .tiles {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 300px), 1fr)); gap: 12px; }}
  .tiles .pic img {{ max-height: none; }}
  .crops a {{ display: inline-block; min-width: 2.6em; padding: 2px 0; }}
  .shots {{ display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }}
  figcaption {{ color: var(--muted); font-size: 13px; margin-top: 4px; }}
  .table-wrap {{ overflow-x: auto; }}
  table {{ border-collapse: collapse; width: 100%; font-size: 12px; }}
  th, td {{ border-bottom: 1px solid var(--line); text-align: left; padding: 5px 6px; vertical-align: top;
    font-family: ui-monospace, Menlo, monospace; }}
  th, td {{ overflow-wrap: normal; word-break: normal; }}
  th {{ color: var(--accent); font-weight: 600; }}
  ul {{ color: var(--muted); padding-left: 20px; }}
  @media (max-width: 600px) {{ .shots {{ grid-template-columns: minmax(0, 1fr); }} }}
  @media (max-width: 480px) {{ dl div {{ grid-template-columns: 6.2em minmax(0, 1fr); gap: 6px; }} dd {{ font-size: 12px; }} }}
</style>
</head>
<body>
<header id="status">
  <h1>{html.escape(title)}</h1>
  <p class="sub">pcbc review, static: the pictures only, no script. index.html beside it is the full page.</p>
  <dl>{facts_html}</dl>
  <p class="toc">{toc}</p>
</header>
<section id="sch"><h2>Schematic</h2>{sch_cap}{sch_html}</section>
<section id="front"><h2>Front copper</h2>{pic(front_svg, "Front copper and silkscreen", "No front copper picture: kicad-cli pcb export svg failed.")}</section>
<section id="back"><h2>Back copper</h2><p class="cap">Seen from below (mirrored).</p>{pic(back_svg, "Back copper and silkscreen, mirrored", "No back copper picture: kicad-cli pcb export svg failed.")}</section>
{inner_html}
<section id="silk"><h2>Silkscreen</h2>{pic(silk_svg, "Front silkscreen", "No silkscreen picture: kicad-cli pcb export svg failed.")}</section>
<section id="both"><h2>Both layers</h2>{pic(copper_svg, "Front and back copper", "No combined copper picture: kicad-cli pcb export svg failed.")}</section>
<section id="three"><h2>3D</h2>{three}</section>
<section id="bom"><h2>BOM</h2>{bom}</section>
<section id="notes"><h2>Notes</h2><ul>{notes_html or "<li>No extra notes.</li>"}</ul></section>
</body>
</html>
"""


_SVG_EXTERNAL = re.compile(r"""(?:\b(?:href|src)\s*=\s*["'](?!#|data:)([^"']*)["'])|(?:url\(\s*["']?(?!#|data:)([^)"']*))|(@import)""", re.I)


def _svg_refs(svg: str) -> list[str]:
    """What an SVG refers to outside itself (a link, an external image, font or stylesheet): it must be nothing."""
    return [next(g for g in m.groups() if g) for m in _SVG_EXTERNAL.finditer(svg)]


def _decodes(mime: str, data: bytes) -> str | None:
    """Why the bytes of a `data:` picture are not a picture of `mime` (None when they are). A structural check (the
    image's signature, its end, an SVG that parses with an <svg> root and refers to nothing); the browser's decode is
    tools/review_static_check.mjs's."""
    if mime == "image/svg+xml":
        import xml.etree.ElementTree as ET

        try:
            root = ET.fromstring(data)
        except ET.ParseError as exc:
            return f"SVG does not parse ({exc})"
        if not root.tag.endswith("svg"):
            return f"root element is {root.tag}, not svg"
        if not (root.get("viewBox") or (root.get("width") and root.get("height"))):
            return "SVG has no size (no viewBox, width or height)"
        text = data.decode("utf-8", "replace")
        if re.search(r"<script|<foreignObject", text, re.I):
            return "SVG carries a script or foreign content"
        if _svg_refs(text):
            return "SVG refers outside itself: " + ", ".join(_svg_refs(text)[:3])
        return None
    if mime == "image/jpeg":
        return None if data[:3] == b"\xff\xd8\xff" and b"\xff\xd9" in data[-16:] and len(data) > 1000 else "not a whole JPEG"
    if mime == "image/png":
        return None if data[:8] == b"\x89PNG\r\n\x1a\n" and b"IEND" in data[-12:] else "not a whole PNG"
    return f"picture type {mime} is not one the page uses"


def static_page_problems(page: str, pictures: dict[str, int] | None = None) -> list[str]:
    """Everything that keeps `page` from being the static review page: a <script> (or an event handler, frame, object,
    stylesheet link or <base>), anything that names a URL other than a `data:` picture or an in-page `#anchor`, a picture
    whose bytes are not a whole picture, a missing section, and a section with fewer pictures than `pictures` asks
    (default STATIC_PICTURES). Empty when the page is whole."""
    from html.parser import HTMLParser

    pictures = STATIC_PICTURES if pictures is None else pictures
    problems: list[str] = []
    found: dict[str, int] = {}
    seen: list[str] = []

    class Reader(HTMLParser):
        section: str | None = None

        def handle_starttag(self, tag, attrs):
            a = dict(attrs)
            if tag in ("script", "iframe", "frame", "object", "embed", "base", "applet", "audio", "video", "source", "form"):
                problems.append(f"has a <{tag}>")
            if tag == "link" and (a.get("rel") or "").lower() != "icon":
                problems.append(f"has a <link rel={a.get('rel')!r}>")
            if tag == "meta" and (a.get("http-equiv") or "").lower() == "refresh":
                problems.append("has a meta refresh")
            for k, v in attrs:
                if k.startswith("on"):
                    problems.append(f"<{tag}> has an event handler ({k})")
                if k in ("src", "href", "srcset", "poster", "action", "data") and v is not None:
                    if not (v.startswith("#") or (k in ("src", "href") and v.startswith("data:"))):
                        problems.append(f"<{tag} {k}> names {v[:80]!r}")
            if tag == "section":
                self.section = a.get("id")
                seen.append(self.section or "")
            if tag == "img":
                m = re.fullmatch(r"data:(image/[\w.+-]+);base64,([A-Za-z0-9+/=]+)", a.get("src") or "")
                if not m:
                    problems.append(f"an <img> in section {self.section} is not a base64 data: picture")
                    return
                try:
                    why = _decodes(m.group(1), base64.b64decode(m.group(2), validate=True))
                except ValueError as exc:
                    why = f"base64 does not decode ({exc})"
                if why:
                    problems.append(f"a picture in section {self.section}: {why}")
                else:
                    found[self.section or ""] = found.get(self.section or "", 0) + 1

        def handle_endtag(self, tag):
            if tag == "section":
                self.section = None

    Reader().feed(page)
    if f'http-equiv="Content-Security-Policy" content="{STATIC_CSP}"' not in page:
        problems.append("does not carry its Content-Security-Policy")
    for key in dict.fromkeys([k for k, _ in STATIC_SECTIONS] + list(pictures)):
        if key not in seen:
            problems.append(f"no section {key}")
    for key, want in pictures.items():
        if found.get(key, 0) < want:
            problems.append(f"section {key} shows {found.get(key, 0)} of {want} pictures")
    return problems


def _static_facts(design, job, pcb: Path, layout: Path, stage: str | None, stale: str | None, gate: dict | None,
                  result: dict, bom_rows: list[list[str]], bodies: tuple[str, bool] | None = None,
                  board_dir: Path | None = None) -> list[tuple[str, str, bool]]:
    """The static page's status header: (label, value, is_bad)."""
    from .netcheck import expected_nets

    w, h, source = _outline_mm(pcb, job)
    facts: list[tuple[str, str, bool]] = [
        ("Size", f"{w:g} × {h:g} mm ({source} outline)", False),
        ("Layers", f"{job.layers} · stackup {job.stackup}", False),
    ]
    if stale and "unfinished" in stale:
        facts.append(("Build", "the route stopped unfinished; these pictures are the board it emitted", True))
    elif stale:
        facts.append(("Build", f"freshest stage: {stage}; later outputs are stale ({stale})", True))
    else:
        facts.append(("Build", f"fresh through {stage}" + (" (fab package written)" if stage == "fab" else ""), False))
    need = sorted(n for n, pads in expected_nets(design).items() if len(pads) >= 2)
    if gate is None:
        reason = "not judged: outputs are stale" if stale and "unfinished" not in stale else "not routed yet"
        facts.append(("Nets", f"{len(need)} to connect; {reason}", bool(stale)))
        facts.append(("KiCad DRC", "not run on this board", False))
    elif "error" in gate:
        facts.append(("Nets", f"{len(need)} to connect; unchecked ({gate['error']})", True))
        facts.append(("KiCad DRC", f"unchecked ({gate['error']})", True))
    else:
        open_nets = sorted(set(gate.get("unconnected_nets") or []))
        routed = len([n for n in need if n not in open_nets])
        facts.append((
            "Nets",
            f"{routed} of {len(need)} routed · {len(open_nets)} unrouted" + (f": {', '.join(open_nets[:12])}" if open_nets else ""),
            bool(open_nets),
        ))
        n_err = len(gate.get("drc_errors") or [])
        facts.append((
            "KiCad DRC",
            f"{n_err} error(s) · {gate.get('drc_warnings', 0)} warning(s) · {gate.get('unconnected', 0)} unconnected item(s)",
            bool(n_err or gate.get("unconnected")),
        ))
        if gate.get("nets"):
            facts.append(("Pad binding", "; ".join(gate["nets"][:3]), True))
    if stage == "fab":
        try:
            silk = json.loads((layout / "fab" / "report.json").read_text()).get("silk") or {}
        except (OSError, ValueError):
            silk = {}
        marked, failed = silk.get("orientation") or [], silk.get("orientation_fails") or []
        if marked or failed:
            refs = ", ".join(str(m).split(":", 1)[0] for m in marked)
            facts.append((
                "Orientation marks",
                f"{len(marked)} marked" + (f" ({refs})" if refs else "") + f" · {len(failed)} failed"
                + (": " + "; ".join(str(f) for f in failed[:3]) if failed else ""),
                bool(failed),
            ))
    sheet = result.get("sheet") or {}
    if sheet.get("from") == "sch stage":
        facts.append(("Schematic", f"the sheet the sch stage passed ({sheet.get('path')})"
                      + (f"; the current schematic.core.py is not built ({sheet['not_built']})" if sheet.get("not_built") else ""),
                      bool(sheet.get("not_built"))))
    elif sheet.get("from") == "review":
        facts.append(("Schematic", "drawn by review from the current sources, no build's sheet"
                      + (f" ({sheet['not_built']})" if sheet.get("not_built") else ""), True))
    netlist = result.get("netlist")
    facts.append((
        "Netlist",
        "kicad-cli reads the same netlist as board.py" if netlist == "verified"
        else "MISMATCH: " + "; ".join(netlist[:3]) if isinstance(netlist, list) else str(netlist),
        netlist != "verified",
    ))
    if bodies is not None:
        facts.append(("3D bodies", bodies[0], bodies[1]))
    facts.append(("Parts", f"{len(design.instances)} parts · {len(design.nets)} nets"
                  + (f" · BOM {max(len(bom_rows) - 1, 0)} lines" if bom_rows else ""), False))
    facts.append(("Board file", _shown(pcb, board_dir) if board_dir is not None else str(pcb), False))
    return facts


def bodies_fact(no_body: dict[str, str] | None, parts: int) -> tuple[str, bool]:
    """The 3D bodies line of both pages and the notes: (sentence, is_bad). `no_body` is `model3d.missing_bodies`
    (None when there is no GLB to measure)."""
    if no_body is None:
        return "unchecked: no GLB was exported", True
    if not no_body:
        return f"every part has one ({parts} of {parts})", False
    return (
        f"{parts - len(no_body)} of {parts} parts; no 3D body: "
        + "; ".join(f"{ref} ({why})" for ref, why in sorted(no_body.items())),
        True,
    )


def _read(path: Path) -> str | None:
    return path.read_text() if path.is_file() else None


def review_gen(layout: Path, pcb: Path | None, base: Path) -> dict:
    """The gen file the reviewed board was emitted from, checked against the build's own record of it
    (2026-10-17: the tab showed `placed/layout.gen.py` whatever board was reviewed, so after `pcbc build` it showed
    an older placement than the routed board on the same page):

    - a `routed/` or `fab/` board: `routed/layout.gen.py`, against the route stage's stamp (`inputs.json`), or,
      when the route stopped unfinished and wrote none, against what it recorded it emitted (`routed/emitted.json`);
    - a `placed/` board (`pcbc pcb`, `--upto place`): `placed/layout.gen.py`, against `placed/inputs.json`.

    The record must hold the gen file's sha256 **and** the board's (for a fab board, the routed board it was made
    from): either one different and the file is stale — named with both hashes, never shown. Returns
    {"path", "stage", "record", "sha", "stale", "text"}; `text` is None whenever `stale` is set."""
    from .build import EMITTED, INPUTS, _read_stamp, _sha

    out: dict = {"path": None, "stage": None, "record": None, "sha": None, "stale": None, "text": None}
    if pcb is None:
        out["stale"] = "no board is reviewed, so no gen file is"
        return out
    try:
        top = Path(pcb).resolve().relative_to(Path(layout).resolve()).parts[0]
    except ValueError:
        top = None
    if top in ("routed", "fab"):
        gen, board_pcb, out["stage"] = layout / "routed" / "layout.gen.py", layout / "routed" / "layout.kicad_pcb", "route"
        rec, out["record"] = _read_stamp(layout / INPUTS), "inputs.json"
        if rec is None:
            rec, out["record"] = _read_stamp(layout / "routed" / EMITTED), f"routed/{EMITTED}"
        board_key = "routed"
    elif top == "placed":
        gen, board_pcb, out["stage"] = layout / "placed" / "layout.gen.py", layout / "placed" / "layout.kicad_pcb", "place"
        rec, out["record"] = _read_stamp(layout / "placed" / INPUTS), f"placed/{INPUTS}"
        board_key = "placed"
    else:
        out["stale"] = f"the reviewed board {_shown(pcb, base)} is not emitted from a gen file"
        return out
    shown = _shown(gen, base)
    out["path"] = shown
    have = _sha(gen)
    out["sha"] = have
    if rec is None:
        out["stale"] = f"{shown} is not shown: the {out['stage']} stage left no record of the gen file it wrote, so nothing says it is the one the reviewed board was emitted from"
    elif have is None:
        out["stale"] = f"{shown} is missing: the {out['stage']} stage's record ({out['record']}) says it wrote {str(rec.get('gen'))[:12]}"
    elif rec.get("gen") != have:
        out["stale"] = f"{shown} is stale and not shown: its sha256 is {have[:12]}, and the {out['stage']} stage's record ({out['record']}) says it wrote {str(rec.get('gen'))[:12]} (edited, or written by another build); run pcbc build"
    elif rec.get(board_key) != _sha(board_pcb):
        out["stale"] = f"{shown} is stale and not shown: it is the one the {out['stage']} stage's record ({out['record']}) names, but that record's board is {str(rec.get(board_key))[:12]} and {_shown(board_pcb, base)} is {str(_sha(board_pcb))[:12]}, so the reviewed board was not emitted from it; run pcbc build"
    else:
        out["text"] = _read(gen)
    return out


def review_sch_gen(layout: Path, base: Path) -> dict:
    """`schematic.gen.py`, checked against the sch stage's own record of it (`schematic.inputs.json`, written only by
    a sch stage that passed) the way `review_gen` checks the layout's (refute2:infra 2026-10-18: the tab showed
    whatever file lay there, so a hand edit, or the first draft a killed sch stage left, read as the build's). The
    record must hold the gen file's sha256 **and** the sheet's (`schematic.kicad_sch` is emitted from gen's
    primitives): either one different, or no record, and the file is named, never shown. Returns
    {"path", "record", "sha", "stale", "text"}; `text` is None whenever `stale` is set."""
    from .build import SCH_INPUTS, _read_stamp, _sha
    from .sch_gen import GEN_FILE

    gen, sheet = layout / GEN_FILE, layout / "schematic.kicad_sch"
    shown = _shown(gen, base)
    have = _sha(gen)
    out: dict = {"path": shown, "record": SCH_INPUTS, "sha": have, "stale": None, "text": None}
    rec = _read_stamp(layout / SCH_INPUTS)
    if have is None:
        out["stale"] = None if rec is None else f"{shown} is missing: the sch stage's record ({SCH_INPUTS}) says it wrote {str(rec.get('gen'))[:12]}"
    elif rec is None:
        out["stale"] = (f"{shown} is not shown: the sch stage left no record of it ({SCH_INPUTS}), so nothing says it is the one the "
                        "sheet was emitted from (the sheet's last sch stage was refused, or did not finish); run pcbc build")
    elif rec.get("gen") != have:
        out["stale"] = f"{shown} is stale and not shown: its sha256 is {have[:12]}, and the sch stage's record ({SCH_INPUTS}) says it wrote {str(rec.get('gen'))[:12]} (edited, or written by another build); run pcbc build"
    elif rec.get("sch") != _sha(sheet):
        out["stale"] = (f"{shown} is stale and not shown: it is the one the sch stage's record ({SCH_INPUTS}) names, but that record's sheet is "
                        f"{str(rec.get('sch'))[:12]} and {_shown(sheet, base)} is {str(_sha(sheet))[:12]}, so the sheet was not emitted from it; run pcbc build")
    else:
        out["text"] = _read(gen)
    return out


def _gen_readability(gen_text: str | None) -> str | None:
    """The `# readability:` line the sch stage heads `schematic.gen.py` with: its own score of the sheet it passed."""
    for line in (gen_text or "").splitlines():
        if line.startswith("# readability: "):
            return line[len("# readability: "):]
    return None


def review_sheet(design, board: Path, layout: Path, out: Path, sch_gen: dict | None = None) -> dict:
    """The one sheet the review pictures, written to `out` (review's own directory, never over the build's sheet), and
    what the page says about it (refute3:infra 2026-10-19: after a sch stage killed following a `schematic.core.py`
    edit, the Schematic tab was review's own drawing of the new core beside a schematic.gen.py tab of the older
    sheet, captioned as the file that sheet was emitted from, with nothing saying the new core was not built).

    - The sch stage's sheet whenever its record (`schematic.inputs.json`, written only by a stage that passed) names
      its bytes: the last sheet a sch stage passed, which staging keeps through a killed or refused stage. Its gen
      tab is shown only when the record names the gen too (`review_sch_gen`). When the sources it reads
      have moved since (`build.sch_reason`), the page says the current `schematic.core.py` is not built, and the
      readability is the stage's own score of that sheet (gen's `# readability:` line), not one of a sheet review
      drew from the new core.
    - Otherwise review's own drawing of the current sources, said to be review's: no sheet a sch stage passed is on
      disk as it wrote it, so no record names the gen beside it and the gen tab is not shown.

    Returns {"from": "sch stage" | "review", "path", "sha", "not_built", "caption", "readability", "notes"}:
    `not_built` is `sch_reason`'s sentence or None; `readability` is the emit's issues (a list) for review's own
    drawing or for the stage's sheet when review's drawing of the same sources is the same bytes, else the stage's
    score line (a str) or None."""
    from .build import SCH_INPUTS, _read_stamp, _sha, sch_reason
    from .sch_core import SCH_CORE_FILE
    from .sch_emit import emit_from_design

    board = Path(board)
    g = sch_gen if sch_gen is not None else review_sch_gen(layout, board.parent)
    built = layout / "schematic.kicad_sch"
    why = sch_reason(layout, board, design)
    report: dict = {}
    try:
        drawn, draw_error = emit_from_design(design, title=board.stem, report=report), None
    except ValueError as exc:
        drawn, draw_error = None, str(exc)
    out = Path(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    res: dict = {"from": None, "path": None, "sha": None, "not_built": why, "caption": None, "readability": None, "notes": []}
    rec = _read_stamp(layout / SCH_INPUTS)
    if rec is not None and built.is_file() and rec.get("sch") == _sha(built):
        text = built.read_text()
        out.write_text(text)
        res.update({"from": "sch stage", "path": _shown(built, board.parent), "sha": _sha(built)})
        res["caption"] = (f"{res['path']}: the sheet the sch stage passed (sha256 {res['sha'][:12]}, as {SCH_INPUTS} records it), "
                          + (f"emitted from the {g['path']} shown in its tab" if g["text"] is not None else f"whose gen file is not shown ({g['stale']})"))
        same = drawn == text
        res["readability"] = report.get("issues", []) if same else _gen_readability(g["text"])
        if why:
            res["caption"] += f"; the current {SCH_CORE_FILE} is not built ({why})"
            res["notes"].append(f"Schematic: the current {SCH_CORE_FILE} is not built: {why}. The sheet shown is the last one the sch stage "
                                f"passed ({res['path']}, sha256 {res['sha'][:12]})"
                                + ("; review draws the same sheet from the current sources" if same else ", drawn before")
                                + "; run pcbc build")
        elif not same:
            res["notes"].append(f"Schematic: review draws a different sheet from the current sources than the one the sch stage passed "
                                f"({res['path']}, sha256 {res['sha'][:12]}), which is the one shown; run pcbc build")
        if draw_error:
            res["notes"].append(f"Schematic: review could not draw the current sources: {draw_error}")
        return res
    res["from"] = "review"
    if drawn is None:
        res["notes"].append(f"Schematic: no sheet the sch stage passed is on disk as it wrote it, and review could not draw one: {draw_error}")
        return res
    out.write_text(drawn)
    res["readability"] = report.get("issues", [])
    res["path"], res["sha"] = _shown(out, board.parent), _sha(out)
    res["caption"] = (f"Drawn by review from the current sources ({res['path']}): no sheet the sch stage passed is on disk as it wrote it"
                      + (f" ({why})" if why else "") + ", so this is no build's sheet")
    res["notes"].append(f"Schematic: {res['caption'][0].lower()}{res['caption'][1:]}; run pcbc build")
    return res



def _review_sources(board: Path, layout: Path, pcb: Path | None = None, gen: dict | None = None, sch_gen: dict | None = None,
                    sheet: dict | None = None) -> dict[str, tuple]:
    """The four files the source tabs show: (path relative to the board.py directory, text or None when the file is
    absent). The two gen tabs are `review_sch_gen`'s and `review_gen`'s: (path, text, why it is not shown[, the tab's
    name]). `sheet` is `review_sheet`'s: a `schematic.core.py` the sheet shown was not drawn from says so."""
    pairs = {
        "schcore": board.parent / "schematic.core.py",
        "placecore": board.parent / "layout.core.py",
    }
    out: dict[str, tuple] = {key: (_shown(path, board.parent), _read(path)) for key, path in pairs.items()}
    if sheet and sheet.get("not_built"):
        where, text = out["schcore"]
        drawn = "the sheet shown was drawn before it" if sheet.get("from") == "sch stage" else "the sheet shown is review's own drawing of it"
        out["schcore"] = (f"{where}: not built ({sheet['not_built']}); {drawn}; run pcbc build", text)
    s = sch_gen if sch_gen is not None else review_sch_gen(layout, board.parent)
    hint = s["path"] + (f": the gen file the sch stage emitted the sheet from (sha256 {s['sha'][:12]}, as {s['record']} records it)" if s["text"] is not None else "")
    out["schgen"] = (hint, s["text"], s["stale"])
    g = gen if gen is not None else review_gen(layout, pcb, board.parent)
    if g["path"] is None:
        out["placegen"] = ("", None, g["stale"], None)
    else:
        who = "the route stage" if g["stage"] == "route" else "the place stage"
        rel = Path(g["path"]).parent.name + "/layout.gen.py"
        hint = f"{g['path']}: the gen file {who} emitted the reviewed board from" + (f" (sha256 {g['sha'][:12]}, as {g['record']} records it)" if not g["stale"] else "")
        out["placegen"] = (hint, g["text"], g["stale"], rel)
    return out


def unfinished_board_stale(layout: Path, base: Path) -> str | None:
    """Why `routed/layout.kicad_pcb`, left with no route stamp, is not the board an unfinished route emitted, or None
    when it is: the board's sha256 against `routed/emitted.json`, the route stage's record of what it left."""
    from .build import EMITTED, NEVER_EDITED, _read_stamp, _sha

    routed = layout / "routed" / "layout.kicad_pcb"
    rec = _read_stamp(layout / "routed" / EMITTED)
    if rec is None:
        return f"{_shown(routed, base)} has no record of what it was routed from: the route stage wrote neither its stamp nor routed/{EMITTED}"
    have = _sha(routed)
    if rec.get("routed") != have:
        return (f"{_shown(routed, base)} is not the board the route stage emitted: its sha256 is {str(have)[:12]}, and routed/{EMITTED} "
                f"records {str(rec.get('routed'))[:12]} ({NEVER_EDITED})")
    return None


def review_job(board: Path, *, open_html: bool = True) -> dict:
    board = Path(board).resolve()
    layout = layout_dir(board)
    out_dir = layout / "review"
    try:
        design = load_board(board)
        job = compile_design(design)
    except (ValueError, TypeError) as exc:
        # A source the build refuses at load (a layout.core.py line naming no part, a net name KiCad cannot hold) is a
        # refusal with its line, as the build's (`build._refused_at_load`), never a traceback; the pages in review/ are of
        # a board this source does not build, so they go to `.prev/review/` (r5b refute: `pcbc review` raised the
        # ValueError and left review/ saying "fresh through fab").
        from .language import _at_board_line, _explain_type_error

        msg = _at_board_line(exc, board) if isinstance(exc, ValueError) else _explain_type_error(exc, board)
        if msg is None:
            raise
        return {"review": str(out_dir), "html": None, "static_html": None, "pcb": None, "stage": None, "stale": None, "steps": [], "refused": True,
                "error": f"the build refuses this source at load: {msg}" + _retire_pages(out_dir, board.parent)}
    # Review reads a stage's files only when that stage's stamp matches (C1): the freshest stage by
    # `stale_reason`, and why the later ones are not, printed in place of their verdicts.
    from .build import stale_reason

    stage, stale = stale_reason(layout, board, design)
    pcb = _best_pcb(layout, stage)
    # A route that stops with a net unfinished emits the board and deliberately
    # writes no success stamp, so the next build does not skip it. The picture
    # is still that emit. A hand-edited or source-stale board does not get here:
    # those come back as a different stage than "place" with this reason.
    if pcb is None and stage == "place" and stale and "no record of what it was routed from" in stale:
        routed = layout / "routed" / "layout.kicad_pcb"
        if routed.is_file():
            # ... and only when it is the board the route recorded it emitted (`routed/emitted.json`): a hand-edited
            # one is no build's board, and the page must not call it the emit beside a gen note saying it is not
            # (refute2:infra 2026-10-18).
            not_emitted = unfinished_board_stale(layout, base=board.parent)
            if not_emitted:
                stale = not_emitted
            else:
                pcb = routed
                stale = "the route stopped unfinished and wrote no stamp"
    steps: list[dict] = []
    result: dict = {
        "review": str(out_dir),
        "html": str(out_dir / "index.html"),  # the full page (tabs, the interactive 3D view)
        "static_html": str(out_dir / "static.html"),  # the same review as pictures, for a viewer that runs no script
        "pcb": str(pcb) if pcb else None,
        "stage": stage,
        "stale": stale,
        "steps": steps,
        "error": None,
    }
    if pcb is None:
        # Refused: no page is written, and none is handed back (refute r3b tools-infra: a review after a killed place
        # exited 0 with `html` naming the untouched pages, which still called the old board fab-fresh). The pages
        # already in review/ are the last review's, of a board this build has since superseded: they are moved to
        # `.prev/review/`, as a refused build stage's output is (`staging.retire`), so nothing at review/ still says
        # "fresh through fab" of a board that is not this build's (refute r4 sch-marks-review).
        result["error"] = "no board the build stamped as fresh" + (f" ({stale})" if stale else "") + _refused_why(layout, board, design) + _retire_pages(out_dir, board.parent)
        result["html"] = result["static_html"] = None
        result["refused"] = True
        return result

    # Every page, picture and report is written into one staging root and replaces review/ in one step when all of it
    # is written (`staging.Stage`, the build's own swap): a review killed or failing part way changes nothing, so
    # index.html and static.html are always one review's, of one board (refute r3b tools-infra: a review killed between
    # its plain writes left index.html the new board's and static.html the old one's, or index.html empty). The review
    # it replaces goes to `.prev/review/`.
    from .staging import Stage

    with Stage(out_dir) as st:
        st.keep(result)
        _write_review(st.dir, board=board, design=design, job=job, layout=layout, stage=stage, stale=stale, pcb=pcb, result=result, steps=steps)
    result["written"] = True
    if open_html:
        webbrowser.open((out_dir / "index.html").as_uri())
        result["opened"] = True
    return result


_PAGES = ("index.html", "static.html")


def _refused_why(layout: Path, board: Path, design) -> str:
    """What a review refused for want of a fresh board tells the owner to do. After a refused sch stage that is the
    refusal itself, with its stage (`build.sch_refusal`): the build stops there, so "run pcbc build" alone would send
    the owner to the build that just refused (refute r4 sch-marks-review, the DS2 copy)."""
    from .build import sch_refusal

    ref = sch_refusal(layout, board, design)
    if ref is None:
        return " — run pcbc build first"
    if not ref["changed"]:
        return (f"; the build stops at the sch stage, which refused this board's sheet when it last ran: {ref['error']}"
                " — nothing it drew from has changed since (board.py, its modules and part files, schematic.core.py,"
                " pcbc), so pcbc build refuses it the same way until the sheet is fixed")
    return (f"; the sch stage refused this board's sheet when it last ran, and {', '.join(ref['changed'])} changed since: "
            f"{ref['error']} — run pcbc build to draw it again")


def _pages_of(d: Path, base: Path) -> str | None:
    """The review pages in `d`, named with the board they show (their report.json), in words; None when there are none."""
    pages = [n for n in _PAGES if (d / n).is_file()]
    if not pages:
        return None
    try:
        rep = json.loads((d / "report.json").read_text())
    except (OSError, ValueError):
        rep = {}
    what = f"the {rep.get('stage')} stage's {_shown(rep['pcb'], base)}" if isinstance(rep, dict) and rep.get("pcb") else "a board its report.json does not name"
    return f"{' and '.join(pages)}, a review of {what}"


def _retire_pages(out_dir: Path, base: Path) -> str:
    """A refused review's last step: the last review's pages in `out_dir` moved to `.prev/review/` (`staging.retire`),
    and what it did, in words. A review/ holding no page is left, and so is the fallback it would replace."""
    from .staging import PREV, retire

    prev = out_dir.parent / PREV / out_dir.name
    was = _pages_of(out_dir, base)
    if was is not None:
        retire(out_dir)
        return f"; the last review's pages ({was}, which this build has superseded) are moved from {_shown(out_dir, base)}/ to {_shown(prev, base)}/"
    kept = _pages_of(prev, base)
    if kept is not None:
        return f"; {_shown(out_dir, base)}/ holds no page; the last review's ({kept}) is in {_shown(prev, base)}/"
    return ""


def _plot_copy(pcb: Path, where: Path) -> Path:
    """`pcb` and its project files (`.kicad_pro`, `.kicad_prl`, `.kicad_dru` of its name) copied into `where`: the board
    kicad-cli plots, which may write beside it."""
    for suffix in (".kicad_pcb", ".kicad_pro", ".kicad_prl", ".kicad_dru"):
        src = pcb.with_suffix(suffix)
        if src.is_file():
            shutil.copy2(src, where / src.name)
    return where / pcb.name


def _write_review(out_dir: Path, *, board: Path, design, job, layout: Path, stage, stale, pcb: Path, result: dict, steps: list) -> None:
    """Every output of one review, written into `out_dir` (the staged review/ directory: `review_job`)."""
    # The one sheet the page pictures (`review_sheet`): the sch stage's last passed sheet, or review's own drawing said
    # to be review's, written in review's own directory: never over the build's `schematic.kicad_sch`, which is the sch
    # stage's output and stamped (fifth review: review rewrote it and the next build blamed pcbc's own write as a hand
    # edit). Its gen tab is checked against the same record (`review_sch_gen`).
    sch_path = out_dir / "schematic.kicad_sch"
    sch_gen_rec = review_sch_gen(layout, board.parent)
    result["sch_gen"] = {k: sch_gen_rec[k] for k in ("path", "record", "sha", "stale")}
    sheet = review_sheet(design, board, layout, sch_path, sch_gen_rec)
    result["sheet"] = {k: sheet[k] for k in ("from", "path", "sha", "not_built")}
    result["schematic"] = str(sch_path) if sheet["path"] else None
    result["readability"] = sheet["readability"]
    netlist_fails: list[str] = []
    if result["schematic"] is None:
        result["netlist"] = "unchecked: no sheet"
    else:
        try:
            netlist_fails = check_schematic(design, sch_path)
            result["netlist"] = "verified" if not netlist_fails else netlist_fails
        except KicadMissing as exc:
            result["netlist"] = f"unchecked: {exc}"

    bom_path = layout / "fab" / "bom.csv"
    bom_rows: list[list[str]] = []
    if stage == "fab" and bom_path.exists():
        with bom_path.open(newline="") as f:
            bom_rows = [row for row in csv.reader(f) if row]

    # Every kicad-cli run reads `plot_pcb`, a copy of the board in the staging root: kicad-cli writes a `.kicad_prl` beside
    # a board it opens, and beside the build's board that file is stamped build output (r4: one review left placed/
    # stale, so the next review found no fresh board and the next build placed again). The staging root is a sibling of
    # the board's own directory (`layout/<name>/.stage-…` beside `placed/`), so a model path relative to the board
    # (`../../../components/...`) names the same file from the copy.
    plot_pcb = _plot_copy(pcb, out_dir.parent)
    cli = kicad_cli()
    front = out_dir / "front.svg"
    back = out_dir / "back.svg"
    copper = out_dir / "copper.svg"
    silk_svg_path = out_dir / "silk.svg"
    glb = out_dir / "board.glb"
    sch_svg_text = None
    stills: list[tuple[str, str, str]] = []

    if not cli.exists() and shutil.which(str(cli)) is None:
        result["error"] = f"kicad-cli not found ({cli})"
    else:
        # The board as the build left it: its silk references were placed by the place stage and are
        # what ships (fab writes none), so review plots them as they are — from `plot_pcb`, its copy.
        # The 3D still renders (the static page's) take longest: they run while the rest is exported.
        from concurrent.futures import ThreadPoolExecutor

        still_pool = ThreadPoolExecutor(max_workers=1)
        still_job = still_pool.submit(_render_stills, cli, plot_pcb, out_dir)
        steps.append(_export_svg(cli, plot_pcb, front, "F.Cu,F.SilkS,Edge.Cuts"))
        steps.append(_export_svg(cli, plot_pcb, silk_svg_path, "F.SilkS,Edge.Cuts"))
        steps.append(_export_svg(cli, plot_pcb, back, "B.Cu,B.SilkS,Edge.Cuts", mirror=True))
        steps.append(_export_svg(cli, plot_pcb, copper, "F.Cu,B.Cu,Edge.Cuts"))
        for layer in inner_layers(job.layers):
            steps.append(_export_svg(cli, plot_pcb, out_dir / f"{layer.replace('.', '_')}.svg", f"{layer},Edge.Cuts"))
        steps.append(_export_glb(cli, plot_pcb, glb))
        sch_dir = out_dir / "sch"
        sch_dir.mkdir(exist_ok=True)
        for old in sch_dir.glob("*.svg"):
            old.unlink()
        if result["schematic"] is not None:
            steps.append(_export_sch_svg(cli, sch_path, sch_dir))
        svgs = sorted(sch_dir.glob("*.svg"))
        if svgs:
            raw = svgs[0].read_text(errors="replace")
            sch_svg_text = crop_svg_to_content(raw)
            if sch_svg_text != raw:
                svgs[0].write_text(sch_svg_text)
        still_steps, stills = still_job.result()
        still_pool.shutdown()
        steps.extend(still_steps)

    def _svg(p: Path) -> str | None:
        return p.read_text(errors="replace") if p.exists() and p.stat().st_size > 80 else None

    glb_b64 = None
    no_body: dict[str, str] | None = None
    if glb.exists() and glb.stat().st_size > 100:
        glb_b64 = base64.b64encode(glb.read_bytes()).decode("ascii")
        result["glb_bytes"] = glb.stat().st_size
        from .model3d import missing_bodies

        no_body = missing_bodies(pcb, glb, [i.ref for i in design.instances], _kicad_env(), shown_from=board.parent)
    result["no_3d_body"] = no_body
    bodies = bodies_fact(no_body, len(design.instances))

    # The gen tab: the gen file this board was emitted from, checked against the build's record (`review_gen`).
    gen_rec = review_gen(layout, pcb, board.parent)
    result["gen"] = {k: gen_rec[k] for k in ("path", "stage", "record", "sha", "stale")}
    gate = _copper_gate(design, plot_pcb, stage, stale)
    # The full page's 3D tab is the GLB; the static page has none, so its notes do not speak of one.
    glb_note = "3D is kicad-cli pcb export glb (tracks, pads, silk, mask)."
    inner = [(layer, _svg(out_dir / f"{layer.replace('.', '_')}.svg")) for layer in inner_layers(job.layers)]
    notes = [
        f"{len(design.instances)} parts, {len(design.nets)} nets",
        "Schematic is pcbc emit from board.py (no default.net).",
        (
            "kicad-cli reads the same netlist as board.py."
            if result.get("netlist") == "verified"
            else f"NETLIST MISMATCH: {'; '.join(netlist_fails)}"
            if netlist_fails
            else f"Netlist {result.get('netlist')}."
        ),
        (
            f"Schematic readability, as the sch stage scored the sheet shown: {result['readability']}."
            if isinstance(result["readability"], str)
            else "Schematic readability: not scored (review did not draw the sheet shown, and its gen file carries no score)."
            if result["readability"] is None
            else "Schematic readability: nothing overlaps."
            if not result["readability"]
            else f"Schematic readability, {len(result['readability'])} warning(s): "
            + "; ".join(result["readability"])
        ),
        *sheet["notes"],
        _copper_note(design, pcb, stage, stale, gate),
        *([f"Gen file: {gen_rec['stale']}."] if gen_rec["stale"] else []),
        *([f"Schematic gen file: {sch_gen_rec['stale']}."] if sch_gen_rec["stale"] else []),
        *([f"BOM: not shown — the fab package is not fresh ({stale or 'the build stopped before fab'})."] if stage != "fab" else []),
        glb_note,
        f"3D bodies: {bodies[0]}.",
        (
            f"3D still renders (static.html): {len(stills)} of {len(STILL_VIEWS)} from kicad-cli pcb render."
            if len(stills) == len(STILL_VIEWS)
            else f"3D still renders (static.html): {len(stills)} of {len(STILL_VIEWS)} — kicad-cli pcb render made no picture for the rest (see report.json)."
        ),
    ]
    if any(s.get("returncode") not in (0, None) for s in steps):
        notes.append("One or more kicad-cli export steps returned non-zero — see report.json.")

    html_text = render_html(
        title=board.stem,
        board_mm=_outline_mm(pcb, job),
        layers=job.layers,
        stackup=job.stackup,
        pcb_name=_shown(pcb, board.parent),
        source_text=board.read_text(),
        sources=_review_sources(board, layout, pcb, gen_rec, sch_gen_rec, sheet),
        sch_caption=sheet["caption"],
        sch_svg=sch_svg_text,
        front_svg=_svg(front),
        back_svg=_svg(back),
        copper_svg=_svg(copper),
        silk_svg=_svg(silk_svg_path),
        glb_b64=glb_b64,
        bom_rows=bom_rows,
        notes=notes,
        bodies=bodies,
        inner_svgs=inner,
    )
    html_path = out_dir / "index.html"
    html_path.write_text(html_text)
    static_text = render_static_html(
        title=board.stem,
        facts=_static_facts(design, job, pcb, layout, stage, stale, gate, result, bom_rows, bodies, board.parent),
        sch_svg=sch_svg_text,
        front_svg=_svg(front),
        back_svg=_svg(back),
        silk_svg=_svg(silk_svg_path),
        copper_svg=_svg(copper),
        stills=stills,
        bom_rows=bom_rows,
        notes=[n for n in notes if n is not glb_note],
        bodies=bodies,
        inner=inner,
        sch_caption=sheet["caption"],
    )
    static_path = out_dir / "static.html"
    static_path.write_text(static_text, encoding="utf-8")
    result["stills"] = len(stills)
    result["static_bytes"] = static_path.stat().st_size
    # What the static page is missing (a picture kicad-cli did not make, say), checked on the page as written.
    result["static_problems"] = static_page_problems(static_text, {**STATIC_PICTURES, **{f"in{k}": 1 for k in range(1, len(inner) + 1)}})
    (out_dir / "report.json").write_text(json.dumps(result, indent=2, default=str) + "\n")
