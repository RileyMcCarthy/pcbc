# pcbc-kicad: the owner's checklist (stages P1 and P2, GUI items)

These steps need KiCad's GUI, which no test starts. They are §34.11.1 row P1 items 7-12, the live-probe items §34.15
left open (§34.14 "The API in the GUI"), and row P2's items or halves of items only the GUI can show (steps 15-27).
Everything `kicad-cli api-server` can serve is automated in `tests/test_live.py` (P1: items 2, 3, 5 and 6, and the
headless halves of 9 and 10) and `tests/test_live_window.py` (P2: items 3, 5, 6, 7, 8 and 10, and the headless halves
of 2, 4, 9, 11 and 13); the window's own logic with no KiCad is in `tests/test_window.py` (items 11, 12 and 14's stored
half) and `tests/test_shim.py`. Their results are in docs/rust-architecture.md §37.

Write each result in the **Record** line of its step (or beside this file, in `CHECKLIST.results.md`), with the date.
Work only on the scratch copies of step 0.4. Nothing here touches your own projects.

Paths: `RUST` is `~/pcbc-wt/rust`, `OWNER` is `~/pcbc-wt/verify-scratch/physics-build/p2-fix/owner`, `VENV` is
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
4. **The checklist projects.** `OWNER/buck` and `OWNER/MaD_Edge` (P1's: a copy of buck kicad-r1 and a copy of your
   MaD_Edge, each with a physics file; buck's `.kicad_pro` holds one seeded DRC exclusion, MaD_Edge's none, since
   Verify physics runs no KiCad DRC on a board with exclusions, §34.6 step 4), and `OWNER/flat/buck` (P2's: buck
   kicad-r1 with appendix A.2 as its physics file, every field of which the window can write; no exclusion). An
   `OWNER` made before the exclusions fix of 2026-11-29 (§37.16) has an exclusion in MaD_Edge too, and seeds that lack
   their marker's layer: make it again (below). The buck sheets are
   saved by the pinned KiCad, so they open with no edits (the corpus's own, written by an older build, opens marked
   modified and would show "unsaved edits (sheet)" with nothing edited). To make them again:
   remove `OWNER`, then in `RUST/pcbc-kicad`:
   `~/pcbc-wt/bin/heavy.py env PCBC_LIVE=1 VENV/bin/python tests/prepare.py OWNER`.
5. **The buttons.** Open `OWNER/buck/buck.kicad_pro` in KiCad, then its PCB editor.
   **Record:** whether four buttons (P, V, F and S tiles) show at the right end of the PCB editor's top toolbar, and
   one (P) at the right end of the schematic editor's, and whether Tools > External Plugins lists Physics window,
   Verify physics, Full check and Sync rules in the PCB editor and Physics window in the schematic editor. Press
   **Verify physics** once: if the plugin cannot find pcbc, the physics window opens with "no pcbc binary at …: Locate
   pcbc"; press **Locate pcbc** and pick the binary of step 0.1. **Record:** whether macOS asked if KiCad may control
   System Events, and whether the physics window came to the front with its Findings tab showing.

## Items of §34.11.1 row P1

7. **Sync rules lists its changes before Apply, and Apply changes Board Setup only as listed.**
   1. With `OWNER/MaD_Edge/MaD_Edge.kicad_pro` open in the PCB editor, open File > Board Setup and note (screenshot)
      Net Classes (`Power`, `Default` and the 23 patterns), Constraints, and Violation Severity. Close it with Cancel.
   2. Press **Sync rules**. A window "pcbc: Sync rules" lists the changes. **Record:** that it appeared before anything
      changed, and its text (copy it). Its first line, seen without scrolling, should say that Ctrl+Z does not undo
      these changes and closing without saving does not discard them, naming `MaD_Edge.kicad_pro` (bug 3, §37.19).
   3. Press **Cancel**. Open Board Setup: **Record** that nothing changed (the physics window's Findings tab says "the
      live changes were not applied").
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
   `OWNER/flat/buck` (no exclusion, so the DRC task runs; on `OWNER/buck` it does not, §34.6 step 4): press **Verify
   physics** and time from the press to the rows showing (a stopwatch). Press it again (cache warm) and time it. Then
   delete `OWNER/flat/buck/.pcbc/circuit.net` and press once more (cold).
   **Record:** the three press-to-rows times, and the window's status line, which gives each step's milliseconds
   (`board`, `pcbc`, `drc`, `total`). Headless (no GUI), Verify physics took 0.50 s cold and 0.10 s warm on this board (§37.2).
10. **Verify physics and Full check write none of your files.** On `OWNER/buck`, with the board saved and unmodified:
    1. In Terminal: `cd OWNER/buck && RUST/target/release/pcbc verify . --fast >/dev/null; RUST/target/release/pcbc verify . >/dev/null; shasum -a 256 buck.kicad_pcb buck.kicad_pro buck.kicad_prl buck.kicad_sch buck.kicad_dru .pcbc/verify/fast.json .pcbc/verify/full.json .pcbc/verify/board.lines`
       (`buck.kicad_dru` exists only after a Sync; a missing file is fine, note it).
    2. Press **Verify physics**, then **Full check**.
    3. Run the same `shasum` line. **Record:** every sha equal before and after, and that
       `.pcbc/verify/live/fast.json` and `.pcbc/verify/live/full.json` now exist.
11. **During an interactive route.** On `OWNER/flat/buck`: press X on a pad and leave the route running (do not finish
    it). Press **Verify physics** (toolbar, or Tools > External Plugins).
    **Record:** whether the press reached the plugin while routing (if pressing ends the route, say so); whether the
    window lists pcbc's findings and says "KiCad DRC not run: finish the route". Then, still routing if you can, select
    a pcbc row and press **Jump**. **Record:** the status bar's message (expected "KiCad is busy (finish the route or
    the dialog): FocusOnItems was not done"). Finish or cancel the route, press Jump again, **Record** whether the view
    zooms to the item.
    Then **while KiCad's own DRC runs**: close buck, open `OWNER/MaD_Edge` (the larger board, no exclusion), open Inspect > Design
    Rules Checker, tick "Refill all zones before performing DRC", press **Run DRC** and at once press **Verify
    physics**. **Record:** whether the press reached the plugin while the DRC ran (if KiCad held it until the DRC
    ended, say so), and the window's note: the design expects "KiCad DRC not run: a DRC is already running" (KiCad
    ends the API's task with "another DRC run is already in progress", api_handler_pcb_tasks.cpp:234-238; headless,
    `kicad-cli api-server` accepted a second `StartDrcTask` sent at once, 5 of 5 on buck and MaD_Edge, so no
    headless run reaches either busy path).
12. **After Verify physics the undo and redo lists are as before and the board is not marked modified.** On a freshly
    opened `OWNER/flat/buck` (no exclusion, so the DRC task runs): move one footprint (M), then Ctrl+Z, so Redo holds that move. Note the Edit menu's Undo and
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
    2. **The plugin's checks keep your exclusions** (§37.16; the GUI pass of 2026-11-29 lost them). Close the DRC
       dialog without running it. In Terminal:
       `python3 -c "import json; print(json.dumps(json.load(open('OWNER/buck/buck.kicad_pro'))['board']['design_settings']['drc_exclusions'], sort_keys=True))"`
       and keep the line. Press **Verify physics**. The window's notes should say "KiCad DRC not run: the board holds 1
       DRC exclusion, and KiCad's DRC task would drop each one whose violation it does not report again; run DRC from
       Inspect > Design Rules Checker". Press **Full check**, then **Sync rules** and **Apply**. Close the PCB editor
       (Discard Changes if asked: Apply marks the board modified). KiCad writes the project's settings as it closes,
       Sync's classes among them (CHECKLIST.results.md bug 3), so compare only the exclusions: run the same line again.
       **Record:** the note, and whether the two lines are equal. Then open the PCB editor again.
    3. `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER push-exclusion` (pushes one more exclusion through
       `SetBoardDesignRules`, on the first marker of a DRC task). Then run DRC from the dialog.
       `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER exclusions`. **Record:** whether the pushed exclusion
       survives the dialog's DRC (headless, the API's DRC task dropped it, §34.1), and whether the seeded one does.
    4. Close the project without saving.

## Items of §34.11.1 row P2: the physics window

Work on `OWNER/flat/buck` unless a step says otherwise. Open `OWNER/flat/buck/buck.kicad_pro`, then both its PCB editor and its
schematic editor. The window's status line gives the closure's first 12 digits; the log of every press is
`$TMPDIR/pcbc-kicad/<action>-<editor>.log`.

15. **The window opens from an action, at the front, with the keyboard.** (Item 1.) With nothing selected, press the
    PCB editor's **Physics window** (P tile).
    **Record:** the time from the press to the window; whether it came to the front of KiCad; whether typing goes
    into it at once (click a field row, press Return: the Set dialog should open and take typing); whether a System
    Events prompt appeared (step 0.5 may have answered it already). Its scope line should read "Scope: the whole
    physics file (nothing selected)" and its rows should start with Board, Ground(GND), Rail(VIN), Rail(5V); under
    Net(SW) a line `switch.no_input (warning) at buck.physics.star:16: …` in amber. With nothing edited no banner
    says "unsaved edits", and none says "KiCad runs from another build" (KiCad runs from `/Applications/KiCad`).
16. **What schematic GetSelection returns, and the schematic scope.** (Item 2.) In the schematic editor:
    1. Select U1's SW pin alone (click the pin's end), press the schematic's **Physics window**.
       **Record:** the scope line (expected "nets SW"), and run `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER selection sch`
       with the same selection: it prints each selected item's type. **Record** the types for: a pin, a symbol, a global
       label, a wire, a junction, a box selection over all of them.
    2. Close `flat/buck`; open `OWNER/MaD_Edge/MaD_Edge.kicad_pro` and its schematic editor. Enter sheet MaD_Edge_Sheet2,
       select the local label IFG_INT, press **Physics window**. **Record:** the scope (expected
       "nets /MaD_Edge_Sheet2/IFG_INT"; headless, KiCad's netlist gave that name). Select the label FG_RX: expected
       net P2 (another driver outranks the label), not FG_RX. Select a bare wire: **Record** its net.
    3. Still on Sheet2, add a local label "P2_UNSAVED" on a free wire end (do not save), select it, press
       **Physics window**. **Record:** the banner (expected "unsaved schematic change: /MaD_Edge_Sheet2/P2_UNSAVED not in
       the saved sheet"; headless, a local label added to buck's root sheet took KiCad's name `/P2_UNSAVED`). Close
       MaD_Edge without saving.
17. **Selecting SW's copper.** (Item 3.) Back on `OWNER/flat/buck` in the PCB editor, press **Verify physics** (the
    window's verdicts become live). Select one SW track and the SW via (shift-click), press **Physics window**.
    **Record:** the rows (expected Net(SW), Path(SW:U1.SW>L1.1), Under(U1)) and their verdict column (expected
    "(live fast)").
18. **Pick in order.** (Item 4.) Press **Pick in order** in the window. In the PCB editor click, one at a time, pad 2
    of J_IN, pad 2 of C_IN2, pad 1 of U1 (each click selecting that pad alone). Press **Pick in order** again.
    **Record:** the scope line (expected "pads J_IN:2, C_IN2:2, U1:1", in that order) and whether polling while you
    clicked was smooth.
19. **Adding a Path from those pads.** (Item 5.) Press **Add…**. The first offer should be
    `Path(GND, J_IN:2, C_IN2:2, U1:1)`. Type `amps = 1` in the fields box and a source, press **Add**.
    **Record:** the status line (`wrote buck.physics.star:N`), the new last line of `OWNER/flat/buck/buck.physics.star`
    (expected `Path("GND", "J_IN.2", "C_IN2.2", "U1.GND", amps = 1, source = "…")`), and that the new row shows
    `temp_rise_c` as owed. Headless the same add gave `pcbc check` exactly one new fact, `path.no_temp_rise`.
20. **A box and a footprint.** (Item 6.) Drag a box over a 5V track and C_OUT1's two pads, press **Physics
    window**: expected scope "nets 5V, GND; pads C_OUT1:1, C_OUT1:2" (a box over a footprint's pads and its body
    selects the footprint, §34.3.2; if so, record that instead) and rows Ground(GND), Rail(5V), the two 5V Paths and
    Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2), which runs through two GND pads. Select L1's footprint alone: expected "nets
    5V, SW; parts L1". **Record** both scope lines and the first one's rows.
21. **A model edit shows within a second.** (Item 7.) With the window open on the whole file, in Terminal append a
    comment to `OWNER/flat/buck/buck.physics.star`, then to `OWNER/flat/buck/h2h_2026_11.star`.
    **Record:** whether the window redraws within about a second each time (the status line's closure changes), and
    that the banner "KiCad's rules are stale: Sync rules" appears (item 10's second half). Headless, the window polls
    every 0.25 s and read and drew a change in 0.11 s. Then:
    1. Append the line `this is not starlark (` to `buck.physics.star`. **Record:** the banner (expected "The physics
       file has an error: load.syntax (error) at buck.physics.star:N: …") and that the Physics tab is empty. Take the
       line out again: the rows come back.
    2. In the PCB editor widen any track (Properties, do not save). **Record:** whether "unsaved edits (board): pcbc
       reads the saved files" shows within about a second with no button pressed, and whether it goes after Edit >
       Undo (KiCad may keep the board marked modified; it goes at the latest when a file changes or a button is
       pressed). Save nothing.
22. **A stale write is refused.** (Item 8.) Select Net(SW)'s `volts` row, press **Set…**, type `13` and a source,
    but before pressing **Set** append a comment to `buck.physics.star` in Terminal (the window reads its rows again
    behind the dialog; the write still goes against the rows the dialog was opened on). Press **Set**.
    **Record:** the message (expected `edit.conflict`), that the file holds your comment and no `volts = 13`, and
    that the rows were read again.
23. **Jumps.** (Item 9.) Select the row Path(SW:U1.SW>L1.1), press **Jump** with the scope taken from the PCB editor:
    **Record** whether the PCB editor zooms to U1 pad 2 and L1 pad 1 and highlights SW. Press the schematic's
    **Physics window** (nothing selected), select the same row, press **Jump**: **Record** whether the schematic zooms
    to U1's SW pin. In the Findings tab (after Verify physics) select a pcbc row with a place and press **Jump**.
    Headless every jump's items were found and `FocusOnItems` refused only because there is no GUI.
24. **A window write reaches KiCad's DRC.** (Item 10.) Set Net(SW)'s `volts` to 13 with a source. Within 2 s,
    `OWNER/flat/buck/buck.kicad_dru`'s canary line should carry the closure's 12 digits the status line shows.
    **Record:** that, and Inspect > Design Rules Checker > Run DRC: the canary message names the new physics hash.
    Then set it back to 12 with its old source (the Set dialog shows it).
25. **A second press raises the window and applies its scope.** (Item 11.) With the window behind KiCad, select SW's
    copper and press **Physics window** again. **Record:** whether no second window opened, the window came to the
    front, and its scope became SW's within about a second.
26. **Both editors.** (Item 13.) Select L1 in the schematic editor and U1 in the PCB editor. Press the schematic's
    **Physics window**: **Record** the scope (expected "parts L1"); press the PCB editor's: expected "nets …; parts U1".
27. **Locate pcbc after a restart; the window after the project closes.** (Items 14, 15.)
    1. If step 0.5 found pcbc without asking, rename `~/.cargo/bin/pcbc` aside for this step (or skip it). Press
       **Physics window**: the banner "no pcbc binary at …: Locate pcbc" shows; locate the binary. Quit KiCad, start it,
       open `OWNER/flat/buck`, press **Physics window**. **Record:** that it opened its rows with no question (the path is
       in `pcbc.json` under KiCad's plugin settings). Put the binary back.
    2. With `OWNER/buck`'s window open, close the project in KiCad (File > Close). Expected within about a second: the
       banner "No KiCad editor has this window's project open: …", and **Verify physics** in the window stops with
       "KiCad has no board open (this window's project is …/owner/buck): nothing was done", never a traceback. Then
       open `OWNER/flat/buck` and its PCB editor (its board is also `buck.kicad_pcb`). Expected: the banner "KiCad has
       another project open (…/owner/flat/buck), not this window's: …", and **Verify physics**, **Full check**, **Sync
       rules**, **Jump** and **Pick in order** in `OWNER/buck`'s window each stop with "KiCad's open board is another
       project's (…/owner/flat/buck/buck.kicad_pcb), not this window's (…/owner/buck): nothing was done in either
       project". **Record:** the banners, the stops, and that neither project's `.pcbc/verify/live/` changed and no DRC
       ran on flat/buck (its markers are as before).
    3. Quit KiCad with the window open. Expected: the window closes within a second, and the log of the action that
       opened it (`$TMPDIR/pcbc-kicad/window-pcb.log` for the PCB editor's Physics window) has the line "the physics
       window ends: the KiCad that opened it (pid …) has quit".
       Start KiCad, open the project and press **Physics window**. **Record:** whether the old window closed, that
       log line, and whether the press opened a new window (not "handed to the project's physics window").

When you are done, remove `~/Documents/KiCad/10.99/plugins/pcbc-kicad` if you do not want the buttons, and untick
Enable KiCad API if you want it off again; pcbc changes neither.
