# pcbc-kicad: the owner's checklist (stage P1, GUI items)

These steps need KiCad's GUI, which no test starts. They are §34.11.1 row P1 items 7-12 and the live-probe items
§34.15 left open (§34.14 "The API in the GUI"). Everything `kicad-cli api-server` can serve is automated in
`tests/test_live.py` (items 2, 3, 5 and 6, and the headless halves of 9 and 10); its results are in
docs/rust-architecture.md §37.

Write each result in the **Record** line of its step (or beside this file, in `CHECKLIST.results.md`), with the date.
Work only on the scratch copies of step 0.4. Nothing here touches your own projects.

Paths: `RUST` is `~/pcbc-wt/rust`, `OWNER` is `~/pcbc-wt/verify-scratch/physics-build/p1/owner`, `VENV` is
`~/pcbc-wt/verify-scratch/plugin-env/venv`.

## 0. Set up (once)

1. **The pcbc binary.** In `RUST`: `cargo build --release`. Then either `cargo install --path crates/pcbc-cli` (puts
   `pcbc` at `~/.cargo/bin/pcbc`, where the plugin looks), or skip the install and pick `RUST/target/release/pcbc`
   when the plugin asks you to Locate pcbc (step 0.5).
   **Record:** which route you took.
2. **The plugin folder.** Copy `RUST/pcbc-kicad` to `~/Documents/KiCad/10.99/plugins/pcbc-kicad` (Finder, or
   `cp -R`). Do not copy `tests/` if you would rather not; the plugin does not need it.
3. **KiCad's API and interpreter.** KiCad > Preferences… > Plugins: tick **Enable KiCad API**; set **Path to Python
   interpreter** to `/opt/homebrew/bin/python3.13` (it should say "Found Python 3.13.3"); press OK. KiCad now builds the
   plugin's environment: `python -m venv`, `pip install --upgrade pip`, then `requirements.txt` (§34.7.3's six pins,
   which you approved on 2026-11-19).
   **Record:** (a) whether "Could not create plugin environment" appeared; (b) whether
   `~/Library/Caches/kicad/10.99/python-environments/org.pcbc.physics/` now exists, and the output of
   `~/Library/Caches/kicad/10.99/python-environments/org.pcbc.physics/bin/python -c "import wx, google.protobuf, pynng; print(wx.version(), google.protobuf.__version__, pynng.__version__)"`;
   (c) roughly how long it took.
4. **The checklist projects.** I made them (a copy of buck kicad-r1 and a copy of your MaD_Edge, each with a physics
   file and one DRC exclusion seeded in its `.kicad_pro`) at `OWNER/buck` and `OWNER/MaD_Edge`. To make them again:
   remove `OWNER`, then in `RUST/pcbc-kicad`:
   `~/pcbc-wt/bin/heavy.py env PCBC_LIVE=1 VENV/bin/python tests/prepare.py OWNER`.
5. **The buttons.** Open `OWNER/buck/buck.kicad_pro` in KiCad, then its PCB editor.
   **Record:** whether three buttons (V, F and S tiles) show at the right end of the top toolbar, and whether Tools >
   External Plugins lists Verify physics, Full check and Sync rules. Press **Verify physics** once: if the plugin
   cannot find pcbc it asks you to locate it; pick the binary of step 0.1. **Record:** whether macOS asked if KiCad may
   control System Events, and whether the findings window came to the front.

## Items of §34.11.1 row P1

7. **Sync rules lists its changes before Apply, and Apply changes Board Setup only as listed.**
   1. With `OWNER/MaD_Edge/MaD_Edge.kicad_pro` open in the PCB editor, open File > Board Setup and note (screenshot)
      Net Classes (`Power`, `Default` and the 23 patterns), Constraints, and Violation Severity. Close it with Cancel.
   2. Press **Sync rules**. A window "pcbc: Sync rules" lists the changes. **Record:** that it appeared before anything
      changed, and its text (copy it).
   3. Press **Cancel**. Open Board Setup: **Record** that nothing changed (the findings window says "the live changes
      were not applied").
   4. Press **Sync rules** again, then **Apply**. Open Board Setup. **Record:** each listed change is there (the
      minimums and severities named; on buck, the `pcbc:5V`, `pcbc:SW` and `pcbc:VIN` classes and their `^5V$`,
      `^SW$`, `^VIN$` patterns), and every value of step 1 not listed is unchanged, `Power`, `Default`, all 23
      patterns and the Violation Severity rows not listed included. Then Ctrl+Z: **Record** whether it undoes any of it
      (the design says it does not).
   5. Repeat 2-4 on `OWNER/buck` (close MaD_Edge first: one project at a time). On buck the list names each net whose
      router width moves (headless it read "the router's width on VIN goes from 1 mm (Power) to 0.541 mm", SW from
      0.8 mm (Switch) and 5V from 1 mm (Power) to 1.09 mm). **Record:** the three lines as the GUI shows them.
8. **Whether the router takes a changed class width at once.** On `OWNER/buck` after step 7.4's Apply: in the PCB
   editor set the track width box (top toolbar) to "use net class width", press X on a pad of net SW and draw a short
   track. **Record:** the width the router draws (pcbc:SW states 1.09 mm at priority -1; buck's own `Switch` class
   states 0.8 mm), and whether it took a reload to get it. Do the same from a pad of net VIN (pcbc:VIN states 0.541 mm,
   under `Power`'s 1 mm: the list of step 7.5 said so). Undo the tracks (Ctrl+Z) afterwards.
9. **Verify physics press to window rows ≤ 2 s, circuit cache warm; the cold time and the DRC task's time.** On
   `OWNER/buck`: press **Verify physics** and time from the press to the rows showing (a stopwatch). Press it again
   (cache warm) and time it. Then delete `OWNER/buck/.pcbc/circuit.net` and press once more (cold).
   **Record:** the three press-to-rows times, and the window's status line, which gives each step's milliseconds
   (`board`, `pcbc`, `drc`, `total`). Headless (no GUI), Verify physics took 0.50 s cold and 0.10 s warm on this board (§37.2).
10. **Verify physics and Full check write none of your files.** On `OWNER/buck`, with the board saved and unmodified:
    1. In Terminal: `cd OWNER/buck && RUST/target/release/pcbc verify . --fast >/dev/null; RUST/target/release/pcbc verify . >/dev/null; shasum -a 256 buck.kicad_pcb buck.kicad_pro buck.kicad_prl buck.kicad_sch buck.kicad_dru .pcbc/verify/fast.json .pcbc/verify/full.json .pcbc/verify/board.lines`
       (`buck.kicad_dru` exists only after a Sync; a missing file is fine, note it).
    2. Press **Verify physics**, then **Full check**.
    3. Run the same `shasum` line. **Record:** every sha equal before and after, and that
       `.pcbc/verify/live/fast.json` and `.pcbc/verify/live/full.json` now exist.
11. **During an interactive route.** On `OWNER/buck`: press X on a pad and leave the route running (do not finish
    it). Press **Verify physics** (toolbar, or Tools > External Plugins).
    **Record:** whether the press reached the plugin while routing (if pressing ends the route, say so); whether the
    window lists pcbc's findings and says "KiCad DRC not run: finish the route". Then, still routing if you can, select
    a pcbc row and press **Jump**. **Record:** the status bar's message (expected "KiCad is busy (finish the route or
    the dialog): FocusOnItems was not done"). Finish or cancel the route, press Jump again, **Record** whether the view
    zooms to the item.
    Then **while KiCad's own DRC runs**: close buck, open `OWNER/MaD_Edge` (the larger board), open Inspect > Design
    Rules Checker, tick "Refill all zones before performing DRC", press **Run DRC** and at once press **Verify
    physics**. **Record:** whether the press reached the plugin while the DRC ran (if KiCad held it until the DRC
    ended, say so), and the window's note: the design expects "KiCad DRC not run: a DRC is already running" (KiCad
    ends the API's task with "another DRC run is already in progress", api_handler_pcb_tasks.cpp:234-238; headless,
    `kicad-cli api-server` accepted a second `StartDrcTask` sent at once, 5 of 5 on buck and MaD_Edge, so no
    headless run reaches either busy path).
12. **After Verify physics the undo and redo lists are as before and the board is not marked modified.** On a freshly
    opened `OWNER/buck`: move one footprint (M), then Ctrl+Z, so Redo holds that move. Note the Edit menu's Undo and
    Redo entries, and whether the title shows the board modified (`*`). Press **Verify physics** and let it finish.
    **Record:** the Edit menu's Undo and Redo entries are as noted (Ctrl+Shift+Z still redoes the move), and the
    modified mark is as before. `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER state` prints KiCad's own
    modified state: run it before and after the press and record both.

## The live probe's GUI items (§34.15, §34.14 "The API in the GUI")

13. **The probe script on the GUI.** Close every project. Open
    `~/pcbc-wt/verify-scratch/api-probe/buck/buck.kicad_pcb` in the PCB editor (the probe refuses any other board, and
    restores what it changes; it never saves). With the API enabled, in Terminal:
    `cd ~/pcbc-wt/verify-scratch/api-probe/probe && VENV/bin/python gui.py /tmp/kicad/api.sock`.
    **Record:** that it ended without "REFUSED", and keep `gui_out/results.json`. It measures: the token and per-call
    time against the GUI's server; `AddToSelection` then `GetSelection` order; `SaveDocumentToString` against the open
    board's file; `FocusOnItems` on a pad; the custom rules, the DRC task's rule names and the modified flag in the PCB
    editor; the board-rules round trip; the net-class composition. Afterwards check
    `shasum -a 256 ~/pcbc-wt/verify-scratch/api-probe/buck/*` against
    `~/pcbc-wt/verify-scratch/api-probe/probe/baseline_buck_sha256.txt`, and **Record** whether they are equal.
14. **Exclusions in the GUI.** Open `OWNER/buck/buck.kicad_pro` (its `.kicad_pro` holds one seeded exclusion).
    1. Before any DRC: Inspect > Design Rules Checker, and look at the board. **Record:** whether the seeded
       exclusion shows as an excluded marker after the load, before a DRC run (and on the dialog's Exclusions count).
    2. `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER push-exclusion` (pushes one more exclusion through
       `SetBoardDesignRules`, on the first marker of a DRC task). Then run DRC from the dialog.
       `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER exclusions`. **Record:** whether the pushed exclusion
       survives the dialog's DRC (headless, the API's DRC task dropped it, §34.1), and whether the seeded one does.
    3. Close the project without saving.

When you are done, remove `~/Documents/KiCad/10.99/plugins/pcbc-kicad` if you do not want the buttons, and untick
Enable KiCad API if you want it off again; pcbc changes neither.
