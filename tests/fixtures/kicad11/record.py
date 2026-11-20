#!/usr/bin/env python3
"""Record the board reader's KiCad 11 known answers (docs/rust-architecture.md §34.9, stage N): boards the pinned
nightly saved, in its file version 20261031. An answer by any other kicad-cli is refused.

usage: record.py <run directory>

- `flipped.kicad_pcb`: `kicad-cli pcb upgrade` of `../flipped/flipped.kicad_pcb` (pcbnew 10.0.6's board of one library
  footprint placed three times, front and flipped). Its known answers stay `../flipped/flipped.json`, KiCad 10.0.6's
  own pad centres and drawing points: the upgrade re-expresses the poses and moves no copper.
- `scale-<case>.kicad_pcb`: `flipped.kicad_pcb` with footprint F1's `(scale 1 1)` written as the case says, and in
  `scales.txt` what the nightly's `pcb upgrade --force` of it gives: KiCad's own reading of it, saved. The cases: `2 2`,
  `1.0 1.0`, `0 0`, `-1 1`, `inf 1`. A save byte-equal to `flipped.kicad_pcb` or to its input is said so; a case KiCad
  refuses to load is its message; any other save is kept as `scale-<case>.saved.kicad_pcb`.
- `scale-2_2.d356` and `flipped.d356`: `kicad-cli pcb export ipcd356` of the scaled board and of `flipped.kicad_pcb`:
  KiCad's own copper, pad by pad, where the scaled footprint's pads are KiCad's scaled ones.
- `transforms.txt`: for each of `TRANSFORMS`, F1's `(transform …)` written so in `flipped.kicad_pcb`, and what the
  nightly's `pcb upgrade --force` of it gives, one line each, the case and its answer parted by a tab: `refused: ` and
  KiCad's message, or `saved: ` and F1's transform as KiCad saved it, on one line.
- `buck-limits-r1.kicad_pcb`: `kicad-cli pcb upgrade` of the corpus's buck limits-r1 board
  (`tests/corpus/h2h-2026-11/buck/limits-r1/buck.kicad_pcb`), whose script wrote both solder masks' `epsilon_r` with
  no material: the board as the pin saves it (§34.11.1 row N, item 4).
- `non_component.kicad_pcb`: `flipped.kicad_pcb` with F1's pad 1 typed `non_component`, and in `scales.txt` what the
  nightly's save of it gives.

Each run copies its board into its own directory of the run directory and runs kicad-cli there, as pcbc runs KiCad:
the environment cleared, HOME and KICAD_CONFIG_HOME inside the run directory, so no user setting reaches the answer.
"""
import os
import re
import shutil
import subprocess
import sys

PINNED = "10.99.0-6353-g0ef63a79e8"
HERE = os.path.dirname(os.path.abspath(__file__))
FLIPPED = os.path.normpath(os.path.join(HERE, "..", "flipped", "flipped.kicad_pcb"))
LIMITS_R1 = os.path.normpath(os.path.join(HERE, "..", "..", "corpus", "h2h-2026-11", "buck", "limits-r1", "buck.kicad_pcb"))
KICAD_CLI = os.environ.get("PCBC_KICAD_CLI") or shutil.which("kicad-cli")
SCALES = [("2_2", "2 2"), ("1.0_1.0", "1.0 1.0"), ("0_0", "0 0"), ("minus1_1", "-1 1"), ("inf_1", "inf 1")]
F1_TRANSFORM = "(transform\n\t\t\t(translate 20 30)\n\t\t\t(rotate 90)\n\t\t\t(scale 1 1)\n\t\t)"
TRANSFORMS = [
    "(transform (scale 1 1) (rotate 90) (translate 20 30))",
    "(transform (rotate 90) (scale 1 1))",
    "(transform (translate 20 30))",
    "(transform)",
    "(transform (translate 1 1) (translate 20 30) (rotate 90) (scale 1 1))",
    "(transform (translate 20 30) (rotate 0) (rotate 90) (scale 1 1))",
    "(transform (translate 20 30 1) (rotate 90) (scale 1 1))",
    "(transform (translate 20) (rotate 90) (scale 1 1))",
    "(transform (translate a 30) (rotate 90) (scale 1 1))",
    "(transform (translate 20 30) (rotate) (scale 1 1))",
    "(transform (translate 20 30) (rotate 90 45) (scale 1 1))",
    "(transform (translate 20 30) (rotate x) (scale 1 1))",
    "(transform (translate 20 30) (rotate 90) (scale))",
    "(transform (translate 20 30) (rotate 90) (scale 1 1 2))",
    "(transform (translate 20 30) (rotate 90) (scale 2))",
    "(transform foo (translate 20 30) (rotate 90) (scale 1 1))",
    "(transform (translate 20 30) (rotate 90) (scale 1 1) (shear 1))",
    "(transform (translate 20 30) (rotate 90) (scale 1 1) (mirror x))",
]


def kicad(run, name, args, board_text):
    """Run kicad-cli on a copy of the board in its own directory; give its result and the directory."""
    work = os.path.join(run, name)
    shutil.rmtree(work, ignore_errors=True)
    for d in ("p", "home", "cfg", "tmp"):
        os.makedirs(os.path.join(work, d))
    with open(os.path.join(work, "p", "b.kicad_pcb"), "w") as f:
        f.write(board_text)
    env = {"PATH": "/usr/bin:/bin", "HOME": os.path.join(work, "home"), "KICAD_CONFIG_HOME": os.path.join(work, "cfg"),
           "TMPDIR": os.path.join(work, "tmp")}
    out = subprocess.run([KICAD_CLI] + args, cwd=os.path.join(work, "p"), env=env, capture_output=True, text=True)
    return out, os.path.join(work, "p")


def saved(run, name, text, force):
    """The nightly's save of the board text, or None and KiCad's message when it refuses it."""
    out, d = kicad(run, name, ["pcb", "upgrade"] + (["--force"] if force else []) + ["b.kicad_pcb"], text)
    msg = (out.stdout + out.stderr).strip().replace("\n", " ")
    after = open(os.path.join(d, "b.kicad_pcb")).read()
    if out.returncode != 0:
        return None, f"rc {out.returncode}: {msg}"
    assert "(version 20261031)" in after and '(generator_version "10.99")' in after, f"{name}: {msg}"
    return after, msg


def d356(run, name, text):
    out, d = kicad(run, name, ["pcb", "export", "ipcd356", "-o", "b.d356", "b.kicad_pcb"], text)
    assert out.returncode == 0, f"{name}: {out.stdout} {out.stderr}"
    # The header names the run's file and the date; neither is the board's.
    lines = [l for l in open(os.path.join(d, "b.d356")).read().split("\n") if not re.match(r"^C  (FILE|DATE|Created)", l)]
    return "\n".join(lines)


def with_f1(text, old, new):
    """`text` with the first `old` in footprint F1 (the board's first footprint) written as `new`."""
    start = text.index('(footprint "Flip"')
    end = text.index('(footprint "Flip"', start + 1)
    body = text[start:end]
    assert body.count(old) >= 1, old
    return text[:start] + body.replace(old, new, 1) + text[end:]


def write(name, text):
    with open(os.path.join(HERE, name), "w") as f:
        f.write(text)


if __name__ == "__main__":
    run = os.path.abspath(sys.argv[1])
    about = subprocess.run([KICAD_CLI, "version", "--format", "about"], capture_output=True, text=True).stdout
    if f"Version: {PINNED}," not in about:
        sys.exit(f"not the pinned kicad-cli {PINNED}: {about.strip()[:200]}")
    base, msg = saved(run, "flipped", open(FLIPPED).read(), False)
    assert base is not None, msg
    write("flipped.kicad_pcb", base)
    write("flipped.d356", d356(run, "flipped-d356", base))
    print(f"flipped: {msg}")
    limits, msg = saved(run, "buck-limits-r1", open(LIMITS_R1).read(), False)
    assert limits is not None, msg
    write("buck-limits-r1.kicad_pcb", limits)
    print(f"buck-limits-r1: {msg}")
    lines = []

    def case(name, label, text):
        write(f"{name}.kicad_pcb", text)
        after, msg = saved(run, name, text, True)
        if after is None:
            lines.append(f"{label}: refused: {msg}")
        elif after == base:
            lines.append(f"{label}: saved byte-equal to flipped.kicad_pcb")
        elif after == text:
            lines.append(f"{label}: saved byte-equal to its input")
        else:
            write(f"{name}.saved.kicad_pcb", after)
            lines.append(f"{label}: saved as {name}.saved.kicad_pcb")
        return after

    for name, scale in SCALES:
        after = case(f"scale-{name}", f"(scale {scale})", with_f1(base, "(scale 1 1)", f"(scale {scale})"))
        if name == "2_2":
            write("scale-2_2.d356", d356(run, "scale-2_2-d356", after))
    answers = []
    for i, written in enumerate(TRANSFORMS):
        after, msg = saved(run, f"transform-{i}", with_f1(base, F1_TRANSFORM, written), True)
        if after is None:
            answers.append(f"{written}\trefused: {msg}")
        else:
            start = after.index("(transform", after.index('(footprint "Flip"'))
            kept = " ".join(after[start:after.index("(property", start)].split())
            answers.append(f"{written}\tsaved: {kept}")
    write("transforms.txt", "\n".join(answers) + "\n")
    print("\n".join(answers))
    case("non_component", "F1 pad 1 non_component", with_f1(base, '(pad "1" smd roundrect', '(pad "1" non_component roundrect'))
    write("scales.txt", "\n".join(lines) + "\n")
    print("\n".join(lines))
