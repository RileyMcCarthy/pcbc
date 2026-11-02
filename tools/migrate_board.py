#!/usr/bin/env python3
"""Convert a Python board.py (and the part.py of every part it loads) to Starlark for the Rust pcbc.

    python3 tools/migrate_board.py examples/buck/buck.py [--out examples/buck/buck.star] [--json]

The conversion is read from the file's syntax tree, never by running it. It keeps every comment and every statement it
does not need to change verbatim, rewrites what the language changed (docs/rust-architecture.md §9), and lists each
change. It never invents a number: an input the stricter spec needs and the file does not give stays absent, and
`pcbc check` reports it.

part.star is written beside each part.py (the board's own copy of the part; the owner's files are converted on copies),
schematic.core.star beside schematic.core.py, and layout.core.star beside layout.core.py.
"""

from __future__ import annotations

import argparse
import ast
import fnmatch
import io
import json
import pathlib
import re
import sys
import tokenize

NET_KIND = {"switch_node": "switch", "analog": "analog"}
DROPPED_NET_KINDS = {"digital", "generic"}
LAYER = re.compile(r"^(F|B|In\d+)\.Cu$")
GLOB = re.compile(r"[*?\[]")
PAIR_STANDARDS = {"usb_hs": ("@pcbc//std/usb.star", "usb2_hs", {"z_diff_ohm": 90})}
COMPONENT_FIELDS = {
    "name", "prefix", "device", "mpn", "manufacturer", "lcsc", "footprint", "symbol", "body_mm", "optional_pins", "symmetric",
    "spice_model", "value",
}


class Report:
    def __init__(self, board: str) -> None:
        self.board = board
        self.changes: list[dict] = []
        self.unconverted: list[dict] = []

    def change(self, line: int, what: str, why: str) -> None:
        self.changes.append({"line": line, "change": what, "why": why})

    def refuse(self, line: int, what: str) -> None:
        self.unconverted.append({"line": line, "what": what})


def src(node: ast.AST) -> str:
    """Python source for a node, with every string literal double-quoted (the files' own style)."""
    text = ast.unparse(node)
    out = []
    for tok in tokenize.generate_tokens(io.StringIO(text).readline):
        if tok.type == tokenize.STRING and tok.string.startswith("'"):
            out.append((tok, json.dumps(ast.literal_eval(tok.string), ensure_ascii=False)))
    for tok, new in reversed(out):
        (_, c0), (_, c1) = tok.start, tok.end  # unparse writes one line
        text = text[:c0] + new + text[c1:]
    return text


def call(name: str, args: list[str], kwargs: list[tuple[str, str]]) -> str:
    parts = args + [f"{k}={v}" if k else v for k, v in kwargs]
    one = f"{name}({', '.join(parts)})"
    if len(one) <= 118:
        return one
    return f"{name}(\n" + "".join(f"    {p},\n" for p in parts) + ")"


def kwargs_of(c: ast.Call) -> list[tuple[str | None, ast.expr]]:
    return [(k.arg, k.value) for k in c.keywords]


def kw_src(pairs: list[tuple[str | None, ast.expr]]) -> list[tuple[str, str]]:
    return [(k, src(v)) if k else ("", "**" + src(v)) for k, v in pairs]


def const(node: ast.expr):
    return node.value if isinstance(node, ast.Constant) else None


def callee(node: ast.AST) -> str | None:
    if isinstance(node, ast.Expr):
        node = node.value
    if isinstance(node, ast.Assign):
        node = node.value
    if isinstance(node, ast.Call):
        f = node.func
        if isinstance(f, ast.Name):
            return f.id
        if isinstance(f, ast.Call) and isinstance(f.func, ast.Name):
            return f.func.id + "()"
    return None


def first_call(stmt: ast.stmt) -> ast.Call | None:
    node = stmt.value if isinstance(stmt, (ast.Expr, ast.Assign)) else None
    return node if isinstance(node, ast.Call) else None


class Converter:
    def __init__(self, path: pathlib.Path) -> None:
        self.path = path
        self.text = path.read_text()
        self.lines = self.text.splitlines()
        self.tree = ast.parse(self.text, str(path))
        self.report = Report(str(path))
        self.loads: dict[str, set[str]] = {}
        self.parts: list[str] = []
        self.net_kind: dict[str, str] = {}
        self.power_globs: list[str] = []
        self.extra_after_board: list[str] = []
        # Net name -> the statement that declares it (Net, Power, Ground), in file order.
        self.declared: dict[str, str] = {}
        # Nets Python compiled as power because a NetReq said kind="power" of a Net() declaration.
        self.to_power: set[str] = set()
        # Layer -> the net poured on it, as the Python tree poured it (Board(planes=) or the implicit back pour).
        self.planes: dict[str, str] = {}
        # Names bound to a loaded part (`SW = load("...")`): their calls place a part.
        self.part_vars: set[str] = set()

    def need(self, module: str, name: str) -> None:
        self.loads.setdefault(module, set()).add(name)

    # ---- the first pass: facts the rewrite of other lines needs --------------------------------------------
    def expand(self, pattern) -> list[str]:
        """A NetReq net argument as the nets it names: a glob (Python NetReq took fnmatch patterns) against the nets
        this file declares, in declaration order; a plain name as itself."""
        if not isinstance(pattern, str):
            return []
        if not GLOB.search(pattern):
            return [pattern]
        return [n for n in self.declared if fnmatch.fnmatchcase(n, pattern)]

    def scan(self) -> None:
        for stmt in self.tree.body:
            calls = [stmt.value] if isinstance(stmt, (ast.Expr, ast.Assign)) and isinstance(stmt.value, ast.Call) else []
            if isinstance(stmt, ast.Assign) and isinstance(stmt.value, ast.Tuple):
                calls = [e for e in stmt.value.elts if isinstance(e, ast.Call)]
            for c in calls:
                if isinstance(c.func, ast.Name) and c.func.id in ("Net", "Power", "Ground") and c.args:
                    name = const(c.args[0])
                    if isinstance(name, str):
                        self.declared.setdefault(name, c.func.id)
            if isinstance(stmt, ast.Assign) and callee(stmt) == "load":
                for t in stmt.targets:
                    if isinstance(t, ast.Name):
                        self.part_vars.add(t.id)
        layers, stackup, planes = None, None, None
        for stmt in self.tree.body:
            c = first_call(stmt)
            if c is None or not isinstance(c.func, ast.Name):
                continue
            if c.func.id == "Board":
                kws = dict(kwargs_of(c))
                layers = const(kws["layers"]) if "layers" in kws else None
                stackup = const(kws["stackup"]) if "stackup" in kws else None
                planes = kws.get("planes")
            if c.func.id != "NetReq":
                continue
            kind = next((const(v) for k, v in kwargs_of(c) if k == "kind"), None)
            nets = [n for a in c.args for n in self.expand(const(a))]
            if kind in NET_KIND:
                for n in nets:
                    self.net_kind[n] = NET_KIND[kind]
            if kind == "power":
                self.power_globs.extend(const(a) for a in c.args if isinstance(const(a), str))
                self.to_power.update(n for n in nets if self.declared.get(n) == "Net")
        # Python: Board(layers=4, stackup="jlcpcb_4l_1oz") by default; a 2-layer stackup is written with layers=2.
        self.layers = layers if layers is not None else (2 if isinstance(stackup, str) and "_2l_" in stackup else 4)
        if planes is not None:
            for elt in planes.elts:  # type: ignore[attr-defined]
                net, lay = (const(e) for e in elt.elts)
                self.planes[lay] = net
        elif self.layers <= 2 and any(fnmatch.fnmatchcase("GND", g) for g in self.power_globs):
            # route_scene.plane_targets: the implicit back pour on two layers only, when a power NetReq names GND.
            self.planes["B.Cu"] = "GND"

    # ---- one statement -------------------------------------------------------------------------------------
    def convert(self, stmt: ast.stmt) -> str | None:
        """The Starlark for one top-level statement, or None to keep its text verbatim ("" drops it)."""
        line = stmt.lineno
        if isinstance(stmt, ast.ImportFrom):
            if stmt.module == "pcbc":
                self.report.change(line, "from pcbc import … removed", "the statements are builtins; standard-library values come in through load()")
                return ""
            self.report.refuse(line, f"from {stmt.module} import …: a local module becomes load(\"{stmt.module}.star\", …) after it is converted itself")
            return None
        if isinstance(stmt, ast.Import):
            self.report.refuse(line, "import: Starlark has no imports")
            return None
        if isinstance(stmt, ast.Assign) and isinstance(stmt.value, ast.Call) and callee(stmt) == "load":
            return f"{self.target(stmt)} = {self.part_call(stmt.value, line)}"
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call):
            c = stmt.value
            if isinstance(c.func, ast.Call) and isinstance(c.func.func, ast.Name) and c.func.func.id == "load":
                inner = self.part_call(c.func, line)
                return call(inner, [src(a) for a in c.args], kw_src(kwargs_of(c)))
        if isinstance(stmt, ast.Assign) and isinstance(stmt.value, ast.Tuple) and all(isinstance(e, ast.Call) for e in stmt.value.elts):
            elts = [self.on_Net(e, line) if callee(e) == "Net" else None for e in stmt.value.elts]  # type: ignore[arg-type]
            if any(elts):
                return f"{self.target(stmt)} = " + ", ".join(new or src(e) for new, e in zip(elts, stmt.value.elts))
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call) and callee(stmt) in self.part_vars:
            out = self.on_place(stmt.value, line)
            if out is not None:
                return out
        if self.splat_first(stmt):
            # Starlark takes no keyword after **kwargs; Python does, and the order means nothing there.
            for node in ast.walk(stmt):
                if isinstance(node, ast.Call):
                    node.keywords = [k for k in node.keywords if k.arg] + [k for k in node.keywords if not k.arg]
            self.report.change(line, "keywords moved before **splat", "Starlark takes no keyword after **kwargs")
            text = src(stmt)
            return text.replace("load(", "part(", 1) if callee(stmt) == "load()" else text
        name = callee(stmt)
        c = first_call(stmt)
        if c is None or name is None:
            return None
        handler = getattr(self, f"on_{name}", None)
        if handler is None:
            return None
        out = handler(c, line)
        if out is None:
            return None
        if isinstance(stmt, ast.Assign) and out:
            return f"{self.target(stmt)} = {out}"
        return out

    def target(self, stmt: ast.Assign) -> str:
        return ast.get_source_segment(self.text, stmt.targets[0]) or src(stmt.targets[0])

    @staticmethod
    def splat_first(stmt: ast.stmt) -> bool:
        for node in ast.walk(stmt):
            if isinstance(node, ast.Call):
                seen = False
                for k in node.keywords:
                    if k.arg is None:
                        seen = True
                    elif seen:
                        return True
        return False

    def part_call(self, c: ast.Call, line: int) -> str:
        path = const(c.args[0]) if c.args else None
        if isinstance(path, str):
            clean = path[2:] if path.startswith("./") else path
            self.parts.append(clean)
            self.report.change(line, f'load("{path}") → part("{clean}")', "load() is Starlark's module import; a part directory is part()")
            return f'part("{clean}")'
        self.report.refuse(line, "load() of a computed path")
        return src(c).replace("load(", "part(", 1)

    def on_place(self, c: ast.Call, line: int) -> str | None:
        """A part placed with `**{"1": X}`: a pin named by a bare number is bound as `p1=` in Starlark."""
        kws: list[tuple[str | None, ast.expr]] = []
        moved: list[str] = []
        for k, v in kwargs_of(c):
            if k is None and isinstance(v, ast.Dict) and all(isinstance(const(key), str) for key in v.keys if key is not None) and None not in v.keys:
                rest_k, rest_v = [], []
                for key, val in zip(v.keys, v.values):
                    name = const(key)
                    if isinstance(name, str) and name.isdigit():
                        kws.append((f"p{name}", val))
                        moved.append(name)
                    else:
                        rest_k.append(key)
                        rest_v.append(val)
                if rest_k:
                    kws.append((None, ast.Dict(keys=rest_k, values=rest_v)))
            else:
                kws.append((k, v))
        if not moved:
            return None
        kws = [kv for kv in kws if kv[0]] + [kv for kv in kws if not kv[0]]
        self.report.change(line, "**{" + ", ".join(f'"{m}": …' for m in moved) + "} → " + ", ".join(f"p{m}=" for m in moved), "a pin named by a bare number is bound as p<number>=, the one spelling for it")
        return call(src(c.func), [src(a) for a in c.args], kw_src(kws))

    def on_Net(self, c: ast.Call, line: int) -> str | None:
        name = const(c.args[0]) if c.args else None
        if name in self.to_power:
            self.report.change(line, f'Net("{name}") → Power("{name}")', 'a NetReq(kind="power") made it a supply in the Python tree; a supply is declared Power()')
            rest = [(k, v) for k, v in kwargs_of(c) if k != "kind"]
            return call("Power", [src(a) for a in c.args], kw_src(rest))
        kind = self.net_kind.get(name)
        if kind is None:
            return None
        self.report.change(line, f'Net("{name}", kind="{kind}")', "a net's kind is on its declaration; it decides which inputs are required, never a number")
        return call("Net", [src(a) for a in c.args], kw_src(kwargs_of(c)) + [("kind", f'"{kind}"')])

    def _passive(self, name: str, c: ast.Call, line: int) -> str | None:
        kws = kwargs_of(c)
        if not any(k in ("P1", "P2") for k, _ in kws):
            return None
        self.report.change(line, "P1=/P2= → p1=/p2=", "one spelling per pin")
        return call(name, [src(a) for a in c.args], kw_src([(k.lower() if k in ("P1", "P2") else k, v) for k, v in kws]))

    def on_Resistor(self, c: ast.Call, line: int) -> str | None:
        return self._passive("Resistor", c, line)

    def on_Capacitor(self, c: ast.Call, line: int) -> str | None:
        return self._passive("Capacitor", c, line)

    def on_Led(self, c: ast.Call, line: int) -> str | None:
        self.report.refuse(line, "Led(): an LED is a fetched part (direction §4d); fetch it and place it with part()")
        return None

    def on_Board(self, c: ast.Call, line: int) -> str:
        kws = {k: v for k, v in kwargs_of(c)}
        stackup = const(kws["stackup"]) if "stackup" in kws else None
        layers = const(kws["layers"]) if "layers" in kws else None
        guessed = stackup is None
        if guessed:
            stackup = "jlcpcb_4l_1oz"
            self.report.refuse(line, "Board() names no stackup: the Python default jlcpcb_4l_1oz (audit-numbers #1) is written with a comment saying so; the board's owner chooses the fab profile")
        self.need("@pcbc//fab/jlcpcb.star", stackup)
        self.report.change(line, f'Board(layers={layers}, stackup="{stackup}") → Board(fab={stackup})', "the copper count is the fab profile's; the profile is cited data in @pcbc//fab/jlcpcb.star")
        lines = [call("Board", [], [("fab", stackup)])]
        if guessed:
            lines[0] += "  # converted: the Python default stackup, not chosen by this board (audit-numbers #1)"
        planes = kws.get("planes")
        if planes is not None:
            for lay, net in self.planes.items():
                lines.append(f'Plane("{net}", "{lay}")')
            self.report.change(line, "Board(planes=[...]) → Plane(net, layer) per plane", "a plane is its own statement on its net")
        elif self.planes:
            for lay, net in self.planes.items():
                lines.append(f'Plane("{net}", "{lay}")')
            self.report.change(line, 'Plane("GND", "B.Cu") added', f"the Python tree poured GND on B.Cu implicitly on {self.layers} layers (route_scene.plane_targets); now written")
        for k in kws:
            if k not in ("layers", "stackup", "planes"):
                self.report.refuse(line, f"Board({k}=)")
        return "\n".join(lines)

    def on_NetReq(self, c: ast.Call, line: int) -> str:
        kws = kwargs_of(c)
        nets = []
        for a in c.args:
            pattern = const(a)
            if isinstance(pattern, str) and GLOB.search(pattern):
                got = self.expand(pattern)
                if not got:
                    self.report.refuse(line, f"NetReq({pattern!r}): the glob names no net this file declares")
                    continue
                self.report.change(line, f"NetReq({pattern!r}) → {', '.join(got)}", "a NetReq names its nets; Starlark's NetReq takes no glob, so a typo cannot silently match nothing")
                nets.extend(json.dumps(n) for n in got)
            else:
                nets.append(src(a))
        keep: list[tuple[str, str]] = []
        extra: list[str] = []
        for k, v in kws:
            if k == "kind":
                kind = const(v)
                if kind in NET_KIND:
                    self.report.change(line, f'NetReq(kind="{kind}") moved to Net(kind="{NET_KIND[kind]}")', "the net's kind is on its declaration")
                elif kind == "power":
                    names = [n for a in c.args for n in self.expand(const(a))]
                    rewritten = [n for n in names if n in self.to_power]
                    why = "Power()/Ground() already say it"
                    if rewritten:
                        why = f"{', '.join(rewritten)} declared with Net() is rewritten as Power(); the rest are Power()/Ground() already"
                    self.report.change(line, 'NetReq(kind="power") dropped', why)
                elif kind in DROPPED_NET_KINDS:
                    self.report.change(line, f'NetReq(kind="{kind}") dropped', "it set no number")
                else:
                    self.report.refuse(line, f'NetReq(kind="{kind}"): no Rust equivalent yet')
            elif k == "max_mm":
                keep.append(("span_mm", src(v)))
                self.report.change(line, "NetReq(max_mm=) → span_mm=", "the node's span, renamed so it is not read as a length budget")
            elif k in ("keep_clear_of", "keep_clear_mm"):
                if k == "keep_clear_of":
                    mm = next((src(x) for kk, x in kws if kk == "keep_clear_mm"), None)
                    victims = nets
                    aggressors = [src(e) for e in v.elts] if isinstance(v, (ast.List, ast.Tuple)) else [src(v)]
                    for vic in victims:
                        for agg in aggressors:
                            if mm is None:
                                self.report.refuse(line, f"keep_clear_of={agg} with no keep_clear_mm: the 3 mm default is gone (audit-numbers #26)")
                            else:
                                extra.append(f"KeepAway({vic}, {agg}, mm={mm})")
                    self.report.change(line, "keep_clear_of= → KeepAway(victim, aggressor, mm=)", "a net-to-net relation")
            elif k == "class_name":
                self.report.change(line, "NetReq(class_name=) dropped", "net classes are compiled from requirements")
            else:
                keep.append((k, src(v)))
        # Direction §0.7: a supply's voltage is its Rail(nominal=, tol_pct=). A volts= on a supply becomes the Rail's
        # nominal; tol_pct= has no Python source, so it is not invented: the Rail is written without it, and pcbc check
        # names it as missing (lang.missing_argument) until the board's owner gives the supply's tolerance.
        volts = next((v for k, v in keep if k == "volts"), None)
        supplies = [n for n in nets if self.is_power(json.loads(n) if n.startswith('"') else n)]
        if volts is not None and supplies:
            source = [(k, v) for k, v in keep if k == "source"]
            for n in supplies:
                extra.insert(0, call("Rail", [n], [("nominal", volts), *source]))
                self.report.refuse(line, f"NetReq({n}, volts={volts}) → Rail({n}, nominal={volts}); tol_pct= is not converted: the Python board gives none, and a Rail needs it (direction §0.7)")
            nets = [n for n in nets if n not in supplies]
            if not [k for k, _ in keep if k not in ("volts", "source")]:
                keep = []
        out = [call("NetReq", nets, keep)] if keep and nets else []
        if not out and not extra:
            self.report.change(line, f"NetReq({', '.join(nets)}) dropped", "after the kind moved it states no number")
        return "\n".join(out + extra)

    def is_power(self, name: str) -> bool:
        """A supply: declared Power(), or a Net() a power NetReq made one."""
        return self.declared.get(name) == "Power" or name in self.to_power

    def reference(self, stmt: str, v: ast.expr, line: int) -> str | None:
        """Python's reference= named a layer; Starlark's names the net poured on it."""
        lay = const(v)
        if not (isinstance(lay, str) and LAYER.match(lay)):
            return src(v)
        net = self.planes.get(lay)
        if net is None:
            self.report.refuse(line, f'{stmt}(reference="{lay}"): reference= names a net now, and the Python tree poured nothing on {lay}')
            return None
        self.report.change(line, f'{stmt}(reference="{lay}") → reference="{net}"', f"reference= names the plane's net; {net} is poured on {lay}")
        return json.dumps(net)

    def on_Path(self, c: ast.Call, line: int) -> str | None:
        kws = kwargs_of(c)
        if any(k == "max_mm" for k, _ in kws):
            self.report.refuse(line, "Path(max_mm=): the Python tree refused it (max_mm= is the span of the net's pads, a NetReq field); left as written, and pcbc check says where it lives")
            return None
        if not any(k == "kind" or (k == "reference" and isinstance(const(v), str) and LAYER.match(const(v))) for k, v in kws):
            return None
        out: list[tuple[str, str]] = []
        for k, v in kws:
            if k == "kind":
                out.append(("sense", "True"))
                self.report.change(line, f'Path(kind="{const(v)}") → sense=True', "the Kelvin junction rule stays; the preset's 0.20 mm / F.Cu / no vias / 15 or 25 mm were rules of thumb (audit-numbers #20, #21)")
            elif k == "reference":
                ref = self.reference("Path", v, line)
                if ref is None:
                    return None
                out.append((k, ref))
            else:
                out.append((k, src(v)) if k else ("", "**" + src(v)))
        return call("Path", [src(a) for a in c.args], out)

    def on_Pair(self, c: ast.Call, line: int) -> str:
        kws = kwargs_of(c)
        kind = next((const(v) for k, v in kws if k == "kind"), None)
        given: list[tuple[str, str]] = []
        std = PAIR_STANDARDS.get(kind) if kind else None
        if kind and std is None:
            self.report.refuse(line, f'Pair(kind="{kind}"): no standard file for it')
        if std:
            module, name, numbers = std
            self.need(module, name)
            self.report.change(line, f'Pair(kind="{kind}") → **{name}', f"the language knows no interface (direction §0.7): the numbers are a cited dict in {module}, spliced as keywords")
        for k, v in kws:
            if k == "kind":
                continue
            if std and k in std[2] and const(v) == std[2][k]:
                self.report.change(line, f"Pair({k}={const(v)}) dropped", f"{std[1]} gives the same number with its citation")
                continue
            if k == "match_mm":
                self.report.refuse(line, f"Pair(match_mm={src(v)}): skew is time now (skew_ps=); mm → ps needs the stackup's velocity, so it is not converted")
                continue
            if k == "vias":
                self.report.refuse(line, "Pair(vias=): use vias_max=")
                continue
            if k == "reference":
                ref = self.reference("Pair", v, line)
                if ref is None:
                    continue
                given.append((k, ref))
                continue
            given.append((k, src(v)))
        if not kind and not any(k == "z_diff_ohm" for k, _ in kws):
            self.report.change(line, "kindless Pair() keeps no 90 ohm default", "audit-numbers #2: check reports pair.no_impedance")
        if std:
            # The library dict carries its own source=; a number the line also writes stays on a second Pair statement
            # (one requirement: pcbc merges statements of one kind on one subject), so each keeps its own source.
            own = call("Pair", [src(a) for a in c.args], given) if given else None
            spliced = call("Pair", [src(a) for a in c.args], [("", "**" + std[1])])
            return spliced if own is None else spliced + "\n" + own
        return call("Pair", [src(a) for a in c.args], given)

    def on_Loop(self, c: ast.Call, line: int) -> str:
        kws = kwargs_of(c)
        for k, v in kws:
            self.report.change(line, f"Loop({k}={src(v)}) dropped", "a loop's budget is its inductance, max_nh= (audit-numbers #25, #27)")
        if not kws:
            self.report.change(line, "Loop() keeps no 6 / 20 mm2 default", "check reports loop.no_budget")
        return call("Loop", [src(a) for a in c.args], [])

    def on_Thermal(self, c: ast.Call, line: int) -> str:
        keep: list[tuple[str, str]] = []
        moved: list[str] = []
        for k, v in kwargs_of(c):
            if k in ("across_planes", "fill"):
                moved.append(f"{k}={src(v)}")
            else:
                keep.append((k, src(v)))
        if moved:
            self.report.change(line, f"Thermal({', '.join(moved)}) moved out", "a layout decision, for layout.core.star (step 4); kept here as a comment")
        if not any(k == "rise_c" for k, _ in keep):
            self.report.change(line, "Thermal() keeps no 10 C default", "audit-numbers #9: check reports thermal.no_rise")
        out = call("Thermal", [src(a) for a in c.args], keep)
        return out + (f"  # layout decision (layout.core.star, step 4): {', '.join(moved)}" if moved else "")

    def on_Chain(self, c: ast.Call, line: int) -> None:
        self.report.refuse(line, "Chain() is Path() since 2026-09-30")

    def on_Bus(self, c: ast.Call, line: int) -> None:
        self.report.refuse(line, "Bus(): clock= named a net in Python and is clock_hz= now; match_mm= is skew_ps=; convert by hand")

    def on_Guard(self, c: ast.Call, line: int) -> None:
        self.report.refuse(line, "Guard(): not in the Rust language yet (step 5); its pitch will derive from rise_ps")

    def on_Isolation(self, c: ast.Call, line: int) -> None:
        self.report.refuse(line, "Isolation(): it now names net groups (a=[...], b=[...]) and insulation=; Regions are layout")

    # ---- the file ------------------------------------------------------------------------------------------
    def run(self) -> str:
        self.scan()
        out: list[str] = []
        consumed_to = 0  # 1-based last line written
        body = list(self.tree.body)
        docstring_end = 0
        if body and isinstance(body[0], ast.Expr) and isinstance(const(body[0].value), str):
            docstring_end = body[0].end_lineno or 0
        for stmt in body:
            start, end = stmt.lineno, stmt.end_lineno or stmt.lineno
            # Comments and blank lines between statements, verbatim.
            out.extend(self.lines[consumed_to : start - 1])
            new = self.convert(stmt)
            if new is None:
                out.extend(self.lines[start - 1 : end])
            else:
                # A rewritten (or dropped) statement keeps its comments: each one inside it goes on its own line
                # above it, at its indent; the comment ending its last line stays at the end of the new line.
                trail = self._trailing_comment(end)
                inner = self._comments(start, end, skip_last=trail is not None)
                indent = re.match(r"\s*", self.lines[start - 1]).group(0)
                out.extend(indent + c for c in inner)
                if new == "":
                    if trail:
                        out.append(indent + trail)
                else:
                    new_lines = new.split("\n")
                    if trail:
                        if len(new_lines) == 1:
                            new_lines[0] += "  " + trail
                        else:
                            new_lines.insert(0, indent + trail)
                    out.extend(new_lines)
            consumed_to = end
        out.extend(self.lines[consumed_to:])
        loads = [
            f'load("{m}", {", ".join(f"{chr(34)}{n}{chr(34)}" for n in sorted(names))})' for m, names in sorted(self.loads.items())
        ]
        # The loads go after the module docstring and the comments that open the file.
        at = docstring_end
        while at < len(out) and out[at].startswith("#"):
            at += 1
        text = "\n".join(out[:at] + loads + out[at:]).rstrip() + "\n"
        while "\n\n\n\n" in text:
            text = text.replace("\n\n\n\n", "\n\n\n")
        return text

    def _comments(self, start: int, end: int, skip_last: bool) -> list[str]:
        """Every comment token in lines start..end (1-based), in order; the last line's when not skip_last."""
        text = "\n".join(self.lines[start - 1 : end]) + "\n"
        out = []
        try:
            for t in tokenize.generate_tokens(io.StringIO(text).readline):
                if t.type == tokenize.COMMENT:
                    if skip_last and t.start[0] == end - start + 1:
                        continue
                    out.append(t.string)
        except (tokenize.TokenError, IndentationError):
            return []
        return out

    def _trailing_comment(self, end: int) -> str | None:
        line = self.lines[end - 1]
        if "#" not in line:
            return None
        # Only a comment after the code, outside a string.
        try:
            toks = list(__import__("tokenize").generate_tokens(iter([line + "\n"]).__next__))
        except Exception:
            return None
        for t in toks:
            if t.type == __import__("tokenize").COMMENT:
                return t.string
        return None


def convert_part(part_dir: pathlib.Path, report: Report) -> None:
    src_file = part_dir / "part.py"
    if not src_file.exists():
        report.refuse(0, f"{part_dir}: no part.py")
        return
    text = src_file.read_text()
    tree = ast.parse(text, str(src_file))
    lines = text.splitlines()
    out: list[str] = []
    done = 0
    for stmt in tree.body:
        out.extend(lines[done : stmt.lineno - 1])
        end = stmt.end_lineno or stmt.lineno
        if isinstance(stmt, ast.ImportFrom) and stmt.module == "pcbc":
            pass
        elif isinstance(stmt, ast.Assign) and isinstance(stmt.value, ast.Call) and getattr(stmt.value.func, "id", "") in ("Component", "Part"):
            call_lines = lines[stmt.lineno - 1 : end]
            for k in stmt.value.keywords:
                if k.arg == "kind" and const(k.value) == "th":
                    # Read off the footprint's pads now; drop the copy (its own line, as pcbc fetch writes it).
                    call_lines = [l for l in call_lines if l.strip() != 'kind="th",']
                    report.change(k.lineno, f"{src_file}: Component(kind=\"th\") dropped", "through-hole is read off the footprint's pads")
                elif k.arg not in COMPONENT_FIELDS:
                    report.refuse(stmt.lineno, f"{src_file}: Component({k.arg}=) is not a Component field")
            if not any(k.arg == "device" for k in stmt.value.keywords):
                # What a part does between its pins is part data (direction §0.7); the prefix is a naming convention,
                # so the converter does not infer it, and the Rust loader refuses the part until it is written.
                report.refuse(stmt.lineno, f"{src_file}: Component() names no device= (resistor, capacitor, inductor, ..., connector, ic, other); write it")
            out.extend(call_lines)
        else:
            report.refuse(stmt.lineno, f"{src_file}: a statement other than part = Component(...)")
            out.extend(lines[stmt.lineno - 1 : end])
        done = end
    out.extend(lines[done:])
    (part_dir / "part.star").write_text("\n".join(out).lstrip("\n").rstrip() + "\n")


# The schematic core's statements and the keywords the Rust language takes for each (docs/rust-architecture.md §15).
SCH_KEYWORDS = {
    "SchSheet": {"paper", "wire_mm"},
    "SchNet": {"wire_mm"},
    "SchRegion": {"members", "title", "at", "row", "col", "outline"},
    "SchPlace": {"at", "to", "pin", "along", "below", "side", "gap", "rotate", "mirror"},
    "SchText": {"at", "rotate", "justify", "hide"},
    "SchLabel": {"pin", "side", "stub"},
    "SchPower": {"pin", "side", "stub", "rotate"},
}


def convert_sch_core(board_dir: pathlib.Path, report: Report) -> pathlib.Path | None:
    """schematic.core.py -> schematic.core.star beside it: every Sch* line verbatim (its syntax is Starlark's), a
    keyword the Rust sheet does not take refused by name (the line is left out, never rewritten into another lock),
    `reason=` dropped (a comment says it)."""
    src_file = board_dir / "schematic.core.py"
    if not src_file.exists():
        return None
    text = src_file.read_text()
    tree = ast.parse(text, str(src_file))
    lines = text.splitlines()
    out: list[str] = []
    done = 0
    for stmt in tree.body:
        out.extend(lines[done : stmt.lineno - 1])
        end = stmt.end_lineno or stmt.lineno
        done = end
        c = stmt.value if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call) else None
        name = getattr(c.func, "id", None) if c is not None else None
        if isinstance(stmt, (ast.Import, ast.ImportFrom)):
            report.change(stmt.lineno, "schematic.core.py: import dropped", "the Sch* statements need no import in schematic.core.star")
            continue
        if name not in SCH_KEYWORDS:
            report.refuse(stmt.lineno, f"schematic.core.py: {ast.unparse(stmt)[:60]} is no schematic statement")
            continue
        bad = [k.arg for k in c.keywords if k.arg not in SCH_KEYWORDS[name] and k.arg != "reason"]
        if name == "SchLabel" and any(k.arg == "at" for k in c.keywords):
            bad.append("at (the Python form's offset, rotate and justify; the Rust on-wire form is at= with side=)")
        if bad:
            report.refuse(stmt.lineno, f"schematic.core.py: {name}() takes no {', '.join(str(b) for b in bad)} in the Rust sheet; the line is left out")
            continue
        segment = lines[stmt.lineno - 1 : end]
        if any(k.arg == "reason" for k in c.keywords):
            reason = next(const(k.value) for k in c.keywords if k.arg == "reason")
            kept = [k for k in c.keywords if k.arg != "reason"]
            c2 = ast.Call(func=c.func, args=c.args, keywords=kept)
            segment = [f"{src(c2)}  # {reason}"]
            report.change(stmt.lineno, f"schematic.core.py: {name}(reason=) moved to a comment", "a lock's reason is a comment")
        out.extend(segment)
    out.extend(lines[done:])
    dst = board_dir / "schematic.core.star"
    dst.write_text("\n".join(out).rstrip() + "\n")
    return dst


# The layout core's Python keywords the Rust table drops, and why (docs/rust-architecture.md §18.2).
LAYOUT_DROPPED = {
    "position": "every Place is in frame coordinates",
    "locked": "every Place in layout.core.star is a lock or a relation",
}
LAYOUT_REFUSED = {
    "gap": "no courtyard gap in the Rust layout (courtyards may not overlap)",
    "overhang": "not in the Rust layout",
    "layer": "front side only (direction §4c)",
    "margin_top": "a centred box: write the box term it resolves to",
    "margin_bottom": "a centred box: write the box term it resolves to",
    "margin_left": "a centred box: write the box term it resolves to",
    "margin_right": "a centred box: write the box term it resolves to",
    "style": "no CSS in the Rust layout",
    "parent": "no Region in the Rust layout",
    "transform": "no CSS in the Rust layout",
    "width": "a Place's box is its courtyard",
    "height": "a Place's box is its courtyard",
}


def _num_src(v: float) -> str:
    r = round(v, 6)
    return str(int(r)) if r == int(r) else repr(r)


def convert_layout_core(board_dir: pathlib.Path, report: Report) -> pathlib.Path | None:
    """layout.core.py -> layout.core.star beside it (docs/rust-architecture.md §18.2): Place(rot=) is rotate= (0, 90,
    180, 270), toward= is side=, from_box="origin" with left/top is at=, position=/locked= dropped and reason= a comment;
    a box term is a frame coordinate in the Rust layout, so a declared outline's right=/bottom= distance becomes the
    coordinate it named; a Keepout's CSS box is box=(x0, y0, x1, y1) and its Python default (copper, via) is written out as
    KiCad's words (copper: tracks, pads, pours); anything the Rust table does not take is refused by name and the
    line left out."""
    src_file = board_dir / "layout.core.py"
    if not src_file.exists():
        return None
    text = src_file.read_text()
    tree = ast.parse(text, str(src_file))
    lines = text.splitlines()
    outline = None
    for stmt in tree.body:
        c = stmt.value if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call) else None
        if c is not None and getattr(c.func, "id", None) == "Outline":
            kw = {k.arg: ast.literal_eval(k.value) for k in c.keywords}
            pos = [ast.literal_eval(a) for a in c.args]
            w = kw.get("width", pos[0] if pos else None)
            h = kw.get("height", pos[1] if len(pos) > 1 else None)
            at = kw.get("at", (0.0, 0.0))
            outline = (float(at[0]), float(at[1]), float(w), float(h))
    out: list[str] = []
    done = 0
    for stmt in tree.body:
        out.extend(lines[done : stmt.lineno - 1])
        end = stmt.end_lineno or stmt.lineno
        done = end
        c = stmt.value if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call) else None
        name = getattr(c.func, "id", None) if c is not None else None
        tail = ""
        if isinstance(stmt, (ast.Import, ast.ImportFrom)):
            report.change(stmt.lineno, "layout.core.py: import dropped", "the layout statements need no import in layout.core.star")
            continue
        if name == "Outline":
            ox, oy, w, h = outline
            out.append(f"Outline(at=({_num_src(ox)}, {_num_src(oy)}), width={_num_src(w)}, height={_num_src(h)})")
            continue
        if name == "Keepout":
            kw = {k.arg: k.value for k in c.keywords}
            kname = ast.literal_eval(c.args[0]) if c.args else ast.literal_eval(kw.pop("name"))
            if "box" in kw:
                x0, y0, x1, y1 = (float(v) for v in ast.literal_eval(kw["box"]))
            else:
                try:
                    left, top = float(ast.literal_eval(kw["left"])), float(ast.literal_eval(kw["top"]))
                    x0, y0 = left, top
                    x1, y1 = left + float(ast.literal_eval(kw["width"])), top + float(ast.literal_eval(kw["height"]))
                except KeyError as e:
                    report.refuse(stmt.lineno, f"layout.core.py: Keepout({kname!r}) has no {e.args[0]}=; the Rust form is box=(x0, y0, x1, y1)")
                    continue
            no_py = tuple(ast.literal_eval(kw["no"])) if "no" in kw else ("copper", "via")
            words = []
            for w in no_py:
                words += {"copper": ["tracks", "pads", "copperpour"], "via": ["vias"]}.get(w, [w])
            words = list(dict.fromkeys(words))
            out.append(
                f"Keepout({json.dumps(kname)}, box=({_num_src(x0)}, {_num_src(y0)}, {_num_src(x1)}, {_num_src(y1)}), no={json.dumps(words)}, layers=\"all\")"
                f"  # converted: the Python keepout's no={list(no_py)!r} (copper: tracks, pads, pours; via: vias)"
            )
            report.change(stmt.lineno, f"layout.core.py: Keepout({kname!r}) written as box= with KiCad's words", "no silent no= set in the Rust layout")
            continue
        if name != "Place":
            report.refuse(stmt.lineno, f"layout.core.py: {ast.unparse(stmt)[:60]} is no layout statement the Rust layout takes")
            continue
        kw = {k.arg: k.value for k in c.keywords}
        ref = ast.literal_eval(c.args[0])
        bad = [k for k in kw if k in LAYOUT_REFUSED and not (k in ("margin_top", "margin_bottom", "margin_left", "margin_right") and False)]
        if bad:
            report.refuse(stmt.lineno, f"layout.core.py: Place({ref!r}) {', '.join(f'{k}= ({LAYOUT_REFUSED[k]})' for k in bad)}; the line is left out")
            continue
        parts = [repr(ref).replace("'", '"')]
        val = lambda k: ast.literal_eval(kw[k])
        if val("from_box") == "origin" if "from_box" in kw else False:
            parts.append(f"at=({_num_src(float(val('left')))}, {_num_src(float(val('top')))})")
            report.change(stmt.lineno, f"Place({ref!r}, from_box=\"origin\") is at=", "at= is the origin")
        elif "at" in kw:
            x, y = val("at")
            parts.append(f"at=({_num_src(float(x))}, {_num_src(float(y))})")
        else:
            if "edge" in kw:
                parts.append(f"edge={json.dumps(val('edge'))}")
            for k in ("left", "right", "top", "bottom"):
                if k not in kw:
                    continue
                v = float(val(k))
                if k in ("right", "bottom"):
                    if outline is None:
                        report.refuse(stmt.lineno, f"layout.core.py: Place({ref!r}, {k}=) measures from an edge, and the board declares no Outline(); the line is left out")
                        parts = None
                        break
                    ox, oy, w, h = outline
                    nv = (ox + w - v) if k == "right" else (oy + h - v)
                    report.change(stmt.lineno, f"Place({ref!r}, {k}={_num_src(v)}) is {k}={_num_src(nv)}", "a box term is a frame coordinate in the Rust layout")
                    v = nv
                parts.append(f"{k}={_num_src(v)}")
            if parts is None:
                continue
            if "to" in kw:
                parts.append(f"to={json.dumps(val('to'))}")
            if "toward" in kw:
                parts.append(f"side={json.dumps(val('toward'))}")
                report.change(stmt.lineno, f"Place({ref!r}, toward=) is side=", "the sheet's word")
        if "rot" in kw or "rotate" in kw:
            r = int(val("rot" if "rot" in kw else "rotate")) % 360
            parts.append(f"rotate={r}")
        if "reason" in kw:
            tail = f"  # {val('reason')}"
        for k in kw:
            if k in LAYOUT_DROPPED:
                report.change(stmt.lineno, f"Place({ref!r}, {k}=) dropped", LAYOUT_DROPPED[k])
        known = {"at", "edge", "left", "right", "top", "bottom", "to", "toward", "rot", "rotate", "reason", "from_box"} | set(LAYOUT_DROPPED)
        unknown = [k for k in kw if k not in known]
        if unknown:
            report.refuse(stmt.lineno, f"layout.core.py: Place({ref!r}) takes no {', '.join(unknown)} in the Rust layout; the line is left out")
            continue
        comment = ""
        rest = lines[end - 1]
        if "#" in rest and rest.rstrip().endswith(")") is False:
            comment = ""
        m = re.search(r"\)\s*(#.*)$", rest)
        if m:
            comment = "  " + m.group(1)
        out.append(f"Place({', '.join(parts)}){tail}{comment}")
    out.extend(lines[done:])
    dst = board_dir / "layout.core.star"
    dst.write_text("\n".join(out).rstrip() + "\n")
    return dst


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("board", type=pathlib.Path)
    ap.add_argument("--out", type=pathlib.Path)
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--layout-only", action="store_true", help="write layout.core.star from layout.core.py and nothing else")
    args = ap.parse_args(argv)
    if args.layout_only:
        report = Report(str(args.board))
        lcore = convert_layout_core(args.board.parent, report)
        doc = {"board": str(args.board), "layout_core": str(lcore) if lcore else None, "changes": report.changes, "unconverted": report.unconverted}
        if args.json:
            print(json.dumps(doc, indent=2))
        else:
            print(f"{args.board.parent / 'layout.core.py'} -> {lcore}")
            for c in report.changes:
                print(f"  line {c['line']}: {c['change']} — {c['why']}")
            for u in report.unconverted:
                print(f"  line {u['line']}: NOT CONVERTED: {u['what']}")
        return 1 if report.unconverted else 0
    conv = Converter(args.board)
    star = conv.run()
    out = args.out or args.board.with_suffix(".star")
    out.write_text(star)
    for rel in sorted(set(conv.parts)):
        convert_part(args.board.parent / rel, conv.report)
    core = convert_sch_core(args.board.parent, conv.report)
    lcore = convert_layout_core(args.board.parent, conv.report)
    doc = {
        "board": str(args.board),
        "wrote": str(out),
        "schematic_core": str(core) if core else None,
        "layout_core": str(lcore) if lcore else None,
        "parts": sorted(set(conv.parts)),
        "changes": conv.report.changes,
        "unconverted": conv.report.unconverted,
    }
    if args.json:
        print(json.dumps(doc, indent=2))
    else:
        print(f"{args.board} -> {out} ({len(doc['parts'])} part.star)")
        for c in conv.report.changes:
            print(f"  line {c['line']}: {c['change']} — {c['why']}")
        for u in conv.report.unconverted:
            print(f"  line {u['line']}: NOT CONVERTED: {u['what']}")
    return 1 if conv.report.unconverted else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
