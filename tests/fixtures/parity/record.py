#!/usr/bin/env python3
"""Record KiCad's sheet-to-board parity on probe boards (docs/rust-architecture.md §32.7): the known answers pcbc's
parity is held to, case by case. An answer by any other kicad-cli than the pin is refused.

usage: record.py <run directory>

Each case is the corpus's buck kicad-r1 project (`tests/corpus/h2h-2026-11/buck/kicad-r1/`), or its c3_usb kicad-r1
for a case named `c3_…`, with its board edited as
`CASES` says: one footprint's text, found by its Reference, has each `old` written as `new` (the old text must stand
in it exactly once), or one of its properties or pads is removed, or the footprint is removed, or a copy of it is added
with another Reference and uuids. A case named `example_<b>` is the example's project as committed (`examples/<b>/`),
unedited. The sheet is never edited, so every case's circuit is the recorded export of that sheet
(`tests/fixtures/circuit/`).

`cases.json` holds each case's board as one splice of its project's board's bytes (`project`, the project's directory
from the repository's root, and the byte range `start` to `end` replaced by `text`), which a test applies to read the
very board KiCad judged; `<case>.parity.json` the
`schematic_parity` section of the pin's `pcb drc --schematic-parity` report on it, each finding's type, severity,
description and its items' descriptions and uuids, in KiCad's order. Each run copies the project into its own directory of the run directory and
runs kicad-cli there, as pcbc runs KiCad: the environment cleared, HOME and KICAD_CONFIG_HOME inside the run
directory, so no user setting reaches the answer.
"""
import json
import os
import re
import shutil
import subprocess
import sys

PINNED = "10.99.0-6353-g0ef63a79e8"
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, "..", "..", ".."))


def project(name):
    """A case's project directory, from the repository's root."""
    if name.startswith("example_"):
        return f"examples/{name[len('example_'):]}"
    return "tests/corpus/h2h-2026-11/" + ("c3_usb/kicad-r1" if name.startswith("c3_") else "buck/kicad-r1")
KICAD_CLI = os.environ.get("PCBC_KICAD_CLI") or shutil.which("kicad-cli")

# Each case: a list of edits. ("edit", REF, old, new): in REF's footprint, `old` written as `new`. ("dropprop", REF,
# NAME): REF's property NAME removed. ("drop", REF): the footprint removed. ("copy", REF, NEW_REF, attr): a copy of REF's footprint as NEW_REF, every uuid in it renewed, its
# path dropped, its (attr …) written as `attr` when one is given.
CASES = {
    "clean": [],
    "value": [("edit", "C_BOOT", '(property "Value" "100nF"', '(property "Value" "99nF"')],
    "dnp": [("edit", "R_EN", "(attr smd)", "(attr smd dnp)")],
    "not_in_bom": [("edit", "R_EN", "(attr smd)", "(attr smd exclude_from_bom)")],
    "mpn_differs": [("edit", "U1", '(property "MPN" "TPS54202DDCR"', '(property "MPN" "TPS54202X"')],
    "description_differs": [("edit", "R_EN", '(property "Description" "100k 1% 0402"', '(property "Description" "other"')],
    "datasheet_differs": [("edit", "R_EN", '(property "Datasheet" ""', '(property "Datasheet" "http://x"')],
    "field_missing": [("edit", "U1", '(property "MPN" "TPS54202DDCR"', '(property "MPNX" "TPS54202DDCR"')],
    "lib_id": [("edit", "U1", '(footprint "buck:SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"', '(footprint "buck:SOT-23-6_other"')],
    "path": [("edit", "U1", '(path "/b021b9d6-78bf-5f25-9cee-efa45e1c57ba")', '(path "/00000000-0000-4000-8000-000000000001")')],
    "pad_net": [("pad", "U1", "5", '(net "GND")')],
    "pad_no_net": [("pad", "U1", "5", None)],
    "pad_unconnected_name": [("pad", "U1", "5", '(net "unconnected-(U1-EN-Pad5)")')],
    "pad_removed": [("droppad", "U1", "6")],
    "pad_renumbered": [("renumber", "U1", "6", "99")],
    "pad_renumbered_no_net": [("renumber", "U1", "6", "99"), ("pad", "U1", "99", None)],
    "missing_fp": [("drop", "R_FB_BOT")],
    "missing_hole": [("drop", "H1")],
    "hole_value": [("edit", "H1", '(property "Value" "M3 NPTH"', '(property "Value" "M2"')],
    "extra_fp": [("copy", "R_EN", "R_X", None)],
    "extra_fp_no_net": [("copy", "R_EN", "R_Y", None), ("pad", "R_Y", "1", None), ("pad", "R_Y", "2", None)],
    "extra_board_only": [("copy", "R_EN", "R_Z", "(attr smd board_only)")],
    "duplicate_ref": [("copy", "R_EN", "R_EN", None)],
    "two_fields": [("edit", "U1", '(property "MPN" "TPS54202DDCR"', '(property "MPN" "TPS54202X"'),
                   ("edit", "U1", '(property "LCSC Part" "C191884"', '(property "LCSC Part" "C1"')],
    "two_attributes": [("edit", "R_EN", "(attr smd)", "(attr smd exclude_from_bom dnp)")],
    # The footprint's Datasheet and Description against a symbol's empty ones: written `~`, or not written at all.
    "datasheet_tilde": [("edit", "R_EN", '(property "Datasheet" ""', '(property "Datasheet" "~"')],
    "datasheet_absent": [("dropprop", "R_EN", "Datasheet")],
    "description_tilde": [("edit", "J_IN", '(property "Description" ""', '(property "Description" "~"')],
    "description_absent": [("dropprop", "J_IN", "Description")],
    # A user field written `~` on the footprint where the symbol's is not empty.
    "mpn_tilde": [("edit", "U1", '(property "MPN" "TPS54202DDCR"', '(property "MPN" "~"')],
    # A through-hole pad (J_IN's, KiCad's "PTH pad"): on another net, and on none.
    "pth_pad_net": [("pad", "J_IN", "1", '(net "5V")')],
    "pth_pad_no_net": [("pad", "J_IN", "1", None)],
    "value_and_lib_id": [("edit", "U1", '(property "Value" "TPS54202DDCR"', '(property "Value" "X"'),
                         ("edit", "U1", '(footprint "buck:SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"', '(footprint "buck:SOT-23-6_other"')],
    "c3_clean": [],
    "c3_nc_pad_removed": [("droppad", "U1", "4")],
    "c3_nc_pad_no_net": [("pad", "U1", "4", None)],
    "c3_nc_pad_other_unconnected": [("pad", "U1", "4", '(net "unconnected-(U1-NC-Pad7)")')],
    "c3_nc_pad_on_a_net": [("pad", "U1", "4", '(net "GND")')],
    "c3_path_nc": [("edit", "U2", '(path "/e265dd8d-ba87-5bee-90bc-805cbee8c2a4")', '(path "/00000000-0000-4000-8000-000000000002")')],
    "c3_path_nc_uuid_name": [("edit", "U2", '(path "/e265dd8d-ba87-5bee-90bc-805cbee8c2a4")', '(path "/00000000-0000-4000-8000-000000000002")'),
                             ("pad", "U2", "4", '(net "unconnected-(e265dd8d-ba87-5bee-90bc-805cbee8c2a4-Pad4)")')],
    "example_buck": [],
    "example_c3_usb": [],
}


def footprints(text):
    """Each top-level footprint's byte span and its Reference."""
    out = []
    for m in re.finditer(r"\n\t\(footprint ", text):
        start = m.start() + 2
        depth, i, quoted = 0, start, False
        while True:
            c = text[i]
            if quoted:
                if c == "\\":
                    i += 1
                elif c == '"':
                    quoted = False
            elif c == '"':
                quoted = True
            elif c == "(":
                depth += 1
            elif c == ")":
                depth -= 1
                if depth == 0:
                    break
            i += 1
        block = text[start:i + 1]
        ref = re.search(r'\(property "Reference" "([^"]*)"', block).group(1)
        out.append((start, i + 1, ref))
    return out


def pad_span(block, number):
    """The byte span of the pad of `number` in a footprint's text."""
    return span(block, r'\n\t\t\(pad "' + re.escape(number) + r'" ', f"no pad {number}")


def span(block, head, missing):
    """The byte span of the one list of a footprint's text that starts where `head` matches."""
    m = re.search(head, block)
    assert m, missing
    start = m.start() + 1
    depth, i, quoted = 0, start, False
    while True:
        c = block[i]
        if quoted:
            if c == "\\":
                i += 1
            elif c == '"':
                quoted = False
        elif c == '"':
            quoted = True
        elif c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return start, i + 1
        i += 1


def renewed(block, n):
    """Every uuid in `block` written anew, deterministically by `n`."""
    count = [0]

    def sub(m):
        count[0] += 1
        return f'(uuid "{n:08x}-0000-4000-8000-{count[0]:012x}")'
    return re.sub(r'\(uuid "[^"]*"\)', sub, block)


def apply(text, edits):
    for e in edits:
        fps = footprints(text)
        if e[0] == "copy":
            _, ref, new_ref, attr = e
            s, t, _ = next(f for f in fps if f[2] == ref)
            block = text[s:t].replace(f'(property "Reference" "{ref}"', f'(property "Reference" "{new_ref}"', 1)
            block = re.sub(r'\n\t\t\(path "[^"]*"\)', "", block)
            if attr:
                block = re.sub(r"\(attr [^)]*\)", attr, block, count=1)
            block = renewed(block, 0x5eed0000 + sum(map(ord, new_ref)))
            block = re.sub(r"\(at ([-\d.]+) ([-\d.]+)", lambda m: f"(at {float(m.group(1)) + 30} {m.group(2)}", block, count=1)
            text = text[:t] + "\n\t" + block + text[t:]
            continue
        ref = e[1]
        s, t, _ = next(f for f in fps if f[2] == ref)
        block = text[s:t]
        if e[0] == "drop":
            line = text.rfind("\n", 0, s)
            text = text[:line] + text[t:]
            continue
        if e[0] == "edit":
            assert block.count(e[2]) == 1, f"{ref}: {e[2]!r} stands {block.count(e[2])} times"
            block = block.replace(e[2], e[3])
        elif e[0] == "pad":
            a, b = pad_span(block, e[2])
            pad = block[a:b]
            if e[3] is None:
                pad = re.sub(r'\n\t\t\t\(net "[^"]*"\)', "", pad)
            elif "(net " in pad:
                pad = re.sub(r'\(net "[^"]*"\)', e[3], pad)
            else:
                pad = pad.replace("\n\t\t\t(uuid", f"\n\t\t\t{e[3]}\n\t\t\t(uuid", 1)
            block = block[:a] + pad + block[b:]
        elif e[0] == "dropprop":
            a, b = span(block, r'\n\t\t\(property "' + re.escape(e[2]) + r'" ', f"{ref}: no property {e[2]}")
            line = block.rfind("\n", 0, a)
            block = block[:line] + block[b:]
        elif e[0] == "droppad":
            a, b = pad_span(block, e[2])
            line = block.rfind("\n", 0, a)
            block = block[:line] + block[b:]
        elif e[0] == "renumber":
            a, b = pad_span(block, e[2])
            block = block[:a] + block[a:b].replace(f'(pad "{e[2]}" ', f'(pad "{e[3]}" ', 1) + block[b:]
        text = text[:s] + block + text[t:]
    return text


def splice(old, new):
    """The one byte range of `old` that `new` replaces: the common prefix and suffix kept."""
    a, b = old.encode(), new.encode()
    start = 0
    while start < min(len(a), len(b)) and a[start] == b[start]:
        start += 1
    end_a, end_b = len(a), len(b)
    while end_a > start and end_b > start and a[end_a - 1] == b[end_b - 1]:
        end_a -= 1
        end_b -= 1
    return {"start": start, "end": end_a, "text": b[start:end_b].decode()}


def kicad(work, args):
    env = {"PATH": "/usr/bin:/bin", "HOME": os.path.join(work, "home"), "KICAD_CONFIG_HOME": os.path.join(work, "cfg"),
           "TMPDIR": os.path.join(work, "tmp")}
    return subprocess.run([KICAD_CLI] + args, cwd=os.path.join(work, "p"), env=env, capture_output=True, text=True)


def main():
    run = os.path.abspath(sys.argv[1])
    v = subprocess.run([KICAD_CLI, "version", "--format", "about"], capture_output=True, text=True).stdout
    version = next((line.split("Version: ", 1)[1].split(",")[0].strip() for line in v.splitlines() if "Version: " in line), "")
    if version != PINNED:
        sys.exit(f"kicad-cli at {KICAD_CLI} is {version!r}, not the pin {PINNED}: nothing is recorded")
    splices = {}
    for name, edits in CASES.items():
        where = project(name)
        src = os.path.join(ROOT, where)
        stem = next(f for f in os.listdir(src) if f.endswith(".kicad_pro"))[: -len(".kicad_pro")]
        board = open(os.path.join(src, f"{stem}.kicad_pcb")).read()
        edited = apply(board, edits)
        splices[name] = {"project": where, **splice(board, edited)}
        work = os.path.join(run, name)
        shutil.rmtree(work, ignore_errors=True)
        for d in ("home", "cfg", "tmp"):
            os.makedirs(os.path.join(work, d))
        shutil.copytree(src, os.path.join(work, "p"), ignore=shutil.ignore_patterns("expected.verify.json", ".pcbc", "*.kicad_prl"))
        with open(os.path.join(work, "p", f"{stem}.kicad_pcb"), "w") as f:
            f.write(edited)
        out = kicad(work, ["pcb", "drc", "--format", "json", "--severity-all", "--units", "mm", "--schematic-parity", "-o", "drc.json", f"{stem}.kicad_pcb"])
        report = os.path.join(work, "p", "drc.json")
        if not os.path.exists(report):
            sys.exit(f"{name}: kicad-cli wrote no report: {out.stdout} {out.stderr}")
        doc = json.load(open(report))
        found = [{"type": p["type"], "severity": p["severity"], "description": p["description"],
                  "items": [{"description": i["description"], "uuid": i.get("uuid", "")} for i in p.get("items", [])]}
                 for p in doc.get("schematic_parity", [])]
        with open(os.path.join(HERE, f"{name}.parity.json"), "w") as f:
            json.dump(found, f, indent=1)
            f.write("\n")
        print(name, len(found), [p["type"] for p in found])
    with open(os.path.join(HERE, "cases.json"), "w") as f:
        json.dump(splices, f, indent=1)
        f.write("\n")


if __name__ == "__main__":
    main()
