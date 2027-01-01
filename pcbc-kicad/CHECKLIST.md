# pcbc-kicad: the owner's checklist (stages P1 and P2, and the redesigned window, GUI items)

These steps need KiCad's GUI, which no test starts. They are §34.11.1 row P1 items 7-12, the live-probe items §34.15
left open (§34.14 "The API in the GUI"), row P2's items or halves of items only the GUI can show (steps 15-27), and
the redesigned window's own (docs/window-redesign.md, steps 28-32).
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
   MaD_Edge, each with a physics file; buck's `.kicad_pro` holds one seeded DRC exclusion, MaD_Edge's none; the
   window's Check runs no KiCad DRC task in your session at all, §34.6 step 4), and `OWNER/flat/buck` (P2's: buck
   kicad-r1 with appendix A.2 as its physics file, every field of which the window can write; no exclusion). An
   `OWNER` made before the exclusions fix of 2026-11-29 (§37.16) has an exclusion in MaD_Edge too, and seeds that lack
   their marker's layer: make it again (below). The buck sheets are
   saved by the pinned KiCad, so they open with no edits (the corpus's own, written by an older build, opens marked
   modified and would show "unsaved schematic edits" with nothing edited). To make them again:
   remove `OWNER`, then in `RUST/pcbc-kicad`:
   `~/pcbc-wt/bin/heavy.py env PCBC_LIVE=1 VENV/bin/python tests/prepare.py OWNER`.
5. **The buttons.** Open `OWNER/buck/buck.kicad_pro` in KiCad, then its PCB editor.
   **Record:** whether three buttons (P, C and S tiles) show at the right end of the PCB editor's top toolbar, and
   one (P) at the right end of the schematic editor's, and whether Tools > External Plugins lists Physics window,
   Check and Sync rules in the PCB editor and Physics window in the schematic editor (Full check went with the one
   Check, and Verify physics became Check, §37.17). Press **Check** (the C tile) once: the physics window opens at
   once and runs its Check; if the
   plugin cannot find pcbc, its attention list says "no pcbc binary at …" with **Locate pcbc**: press it and pick the
   binary of step 0.1. **Record:** whether macOS asked if KiCad may control System Events, and whether the physics
   window came to the front with its run strip showing the Check's steps. `OWNER/buck`'s physics file is the corpus's
   `buck.gate-h2h.physics.star`, whose `buck(gate = True)` builds every statement, so each is read-only. **Record:**
   whether each statement row's By says "read-only", in plain type, and whether the SW Path's row, "Path on SW: U1.SW
   (TPS54202DDCR) → L1.1 (15uH)", shows its whole words, with no "…", even on the 1372 pt display (§37.21).

## Items of §34.11.1 row P1

7. **Sync rules lists its changes before Apply, and Apply changes Board Setup only as listed.**
   1. With `OWNER/MaD_Edge/MaD_Edge.kicad_pro` open in the PCB editor, open File > Board Setup and note (screenshot)
      Net Classes (`Power`, `Default` and the 23 patterns), Constraints, and Violation Severity. Close it with Cancel.
   2. Press **Sync rules**. A window "pcbc: Sync rules" lists the changes. **Record:** that it appeared before anything
      changed, and its text (copy it). Below the list, in a line of its own that no scrolling hides, the warning should
      say that Ctrl+Z does not undo these changes, that Discard Changes may not either, naming `MaD_Edge.kicad_pro`,
      and that saving keeps them (bug 3, §37.19).
   3. Press **Discard**. Open Board Setup: **Record** that nothing changed (the physics window's Activity tab says "the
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
   under `Power`'s 1 mm: the list of step 7.5 said so). Turn off "use existing track width" beside the box first, or
   the route takes the old track's width. On 2026-12-29 both nets drew 0.127 mm until Board Setup > OK or a reopened PCB
   editor, so after Apply the window's top should say "Before routing, press OK in File > Board Setup or reopen the PCB
   editor: …" with **Done**. **Record** that the line shows, that it stays after a Check, and that Done takes it away.
   Undo the tracks (Ctrl+Z) afterwards.
9. **The Check's time, and its steps on screen.** On `OWNER/flat/buck`: press **Check** (the C tile; it runs the
   window's Check, docs/window-redesign.md decision 1) and watch the run strip at the window's foot: "Check · step i of 10:
   …", a gauge that moves a whole step at a time, a spinner and the elapsed seconds, with "(last run t)" from the second
   press on. Time from the press to "done". Press **Check** in the window again (cache warm). Then delete
   `OWNER/flat/buck/.pcbc/circuit.net` and press once more (cold).
   **Record:** the three press-to-done times, and the run strip's "done … in t s (…)" line, which gives pcbc's phases.
   Headless the Check took 4.8 s on buck (pcbc 4.1 s: circuit 0.9, KiCad ERC 0.9, KiCad DRC 1.4) (§37.17).
10. **The Check writes none of your files.** On `OWNER/buck`, with the board saved and unmodified:
    1. In Terminal: `cd OWNER/buck && RUST/target/release/pcbc verify . >/dev/null; shasum -a 256 buck.kicad_pcb buck.kicad_pro buck.kicad_prl buck.kicad_sch buck.kicad_dru .pcbc/verify/record.json .pcbc/verify/board.lines`
       (`buck.kicad_dru` exists only after a Sync; a missing file is fine, note it).
    2. Press **Check**.
    3. Run the same `shasum` line. **Record:** every sha equal before and after, that `.pcbc/verify/live/record.json`
       now exists, and that the board shows no new DRC marker (the Check runs KiCad's DRC on pcbc's copy, never in your
       session).
11. **During an interactive route.** On `OWNER/flat/buck`: press X on a pad and leave the route running (do not finish
    it). Press **Check** (the C tile, or Tools > External Plugins).
    **Record:** whether the press reached the plugin while routing (if pressing ends the route, say so), and whether
    the Check ran to "done" (no KiCad DRC task is asked of KiCad any more, so nothing is refused). Then, still routing
    if you can, select a row and press **Jump** in the detail pane. **Record:** the Activity tab's last row (expected
    "KiCad is busy (finish the route or the dialog): GetItems was not done"). Finish or cancel the route, press
    Jump again, **Record** whether the view zooms to the item.
12. **After a Check the undo and redo lists are as before and the board is not marked modified.** On a freshly opened
    `OWNER/flat/buck`: move one footprint (M), then Ctrl+Z, so Redo holds that move. Note the Edit menu's Undo and
    Redo entries, and whether the title shows the board modified (`*`). Press **Check** and let it finish.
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
       and keep the line. Press **Check** (the C tile: KiCad's DRC runs on pcbc's copy, never as a
       task in your session). Then **Sync rules** and **Apply**. Close the PCB editor
       (Discard Changes if asked: Apply marks the board modified). KiCad writes the project's settings as it closes,
       Sync's classes among them (CHECKLIST.results.md bug 3), so compare only the exclusions: run the same line again.
       **Record:** whether the two lines are equal. Then open the PCB editor again.
    3. `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER push-exclusion` (pushes one more exclusion through
       `SetBoardDesignRules`, on the first marker of a DRC task). Then run DRC from the dialog.
       `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER exclusions`. **Record:** whether the pushed exclusion
       survives the dialog's DRC (headless, the API's DRC task dropped it, §34.1), and whether the seeded one does.
    4. Close the project without saving.

## Items of §34.11.1 row P2: the physics window

Work on `OWNER/flat/buck` unless a step says otherwise. Open `OWNER/flat/buck/buck.kicad_pro`, then both its PCB editor and its
schematic editor. The window (docs/window-redesign.md §1): a top bar (Check, Sync rules, the scope with Whole file, Add
requirement…, Show), the attention list, the Requirements, Findings and Activity tabs on the left, the detail of the
selection on the right, and the run strip at the foot. `OWNER/flat/buck/.pcbc/window/state.json` holds what it draws;
the log of every press is `$TMPDIR/pcbc-kicad/<action>-<editor>.log`.

15. **The window opens from an action, at the front, with the keyboard.** (Item 1.) With nothing selected, press the
    PCB editor's **Physics window** (P tile).
    **Record:** the time from the press to the window (it shows at once, its run strip reading while the rows load);
    whether it came to the front of KiCad; whether typing goes into it at once (select a field row such as Net(SW)'s
    `volts` and type a digit: the Value box in the detail pane should take it). Its scope reads "Scope: whole file",
    Whole file is disabled, and Requirements is selected with its first row. Rows start with Board, Ground(GND),
    Rail(VIN), Rail(5V); under Net(SW) a row `switch.no_input` · `warning` in amber. With nothing edited, no attention
    row says "unsaved schematic edits", and none says "KiCad runs from another build".
16. **What schematic GetSelection returns, and the schematic scope.** (Item 2.) In the schematic editor:
    1. Select U1's SW pin alone (click the pin's end), press the schematic's **Physics window**.
       **Record:** the scope (expected "Scope: nets SW"), and run `VENV/bin/python RUST/pcbc-kicad/tests/gui_steps.py OWNER selection sch`
       with the same selection: it prints each selected item's type. **Record** the types for: a pin, a symbol, a global
       label, a wire, a junction, a box selection over all of them.
    2. Close `flat/buck`; open `OWNER/MaD_Edge/MaD_Edge.kicad_pro` and its schematic editor. Enter sheet MaD_Edge_Sheet2,
       select the local label IFG_INT, press **Physics window**. **Record:** the scope (expected
       "nets /MaD_Edge_Sheet2/IFG_INT"). Select the label FG_RX: expected net P2 (another driver outranks the label),
       not FG_RX. Select a bare wire: **Record** its net.
    3. Still on Sheet2, add a local label "P2_UNSAVED" on a free wire end (do not save), select it, press
       **Physics window**. **Record:** the attention rows (expected "unsaved schematic change:
       /MaD_Edge_Sheet2/P2_UNSAVED not in the saved sheet" and "unsaved schematic edits: pcbc reads the saved sheet and
       project"). Close MaD_Edge without saving.
17. **Selecting SW's copper, and what is confirmed.** (Item 3.) Back on `OWNER/flat/buck` in the PCB editor, press
    **Check**. Select one SW track and the SW via (shift-click), press **Physics window**.
    **Record:** the rows (expected Net SW, Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH), Under U1 (TPS54202DDCR),
    with no file or line on any row), each statement's counts (e.g. "1 FAIL · 1 pass"), and the run strip's first line
    (expected "Verdicts: Check · live board, saved sheet and project · <time> · current"). At the window's first widths
    the Path's row shows its whole words, with no "…", even on the 1372 pt display: **Record** whether it does, and
    that the detail pane's head gives the same words when the row is selected. The Path's `current` row reads Required
    "≥ 0.781437 mm", Measured "0.5 mm", Status FAIL. Select it: the detail pane gives "required ≥ 0.781437 mm ·
    measured 0.5 mm", pcbc's reason word for word, its checker and evidence, and last "Path(SW:U1.SW>L1.1), stated at
    buck.physics.star:28". Whether the words and colours match (FAIL red and bold, pass green, not checked grey). No
    row is a clearance or a separation: KiCad's DRC decides those, and its findings are under Findings (§37.17 item
    11). Select the Path's own row: the detail pane's text starts with "U1  TPS54202DDCR — 4.5-28 V in, 2 A synchronous
    buck, 500 kHz, SOT-23-6" and "L1  15uH — 15uH 20% shielded power inductor 7x6.6 mm". In the schematic editor, open
    U1's and L1's Symbol Properties (E). **Record:** whether each Value and Description there is the one the row and
    the detail pane give (§37.21). Under Findings, select the `judge.width` FAIL: expected "requirement: Path on SW:
    U1.SW (TPS54202DDCR) → L1.1 (15uH)", then "Path(SW:U1.SW>L1.1), stated at buck.physics.star:28".
18. **Pick pads in order.** (Item 4.) Press **Add requirement…**, pick Path, then **Pick pads in order** in the detail
    pane. In the PCB editor click, one at a time, pad 2 of J_IN, pad 2 of C_IN2, pad 1 of U1 (each click selecting
    that pad alone). Press **Pick pads in order** again.
    **Record:** the stations (expected GND, J_IN:2, C_IN2:2, U1:1, in that order) and whether polling was smooth.
19. **Adding a Path from those pads.** (Item 5.) In the Add page's fields type `1` beside `amps` and a source, press
    **Add**. **Record:** Activity's row ("Add Path(…) · written buck.physics.star:N; rules written; …; Check queued"),
    the new last line of `OWNER/flat/buck/buck.physics.star` (expected `Path("GND", "J_IN.2", "C_IN2.2", "U1.GND", amps
    = 1, source = "…")`), that the new statement shows `temp_rise_c` as owed, and that a Check then ran by itself
    (decision 3).
20. **A box and a footprint.** (Item 6.) Drag a box over a 5V track and C_OUT1's two pads, press **Physics
    window**: expected scope "nets 5V, GND; pads C_OUT1:1, C_OUT1:2" (a box over a footprint's pads and its body
    selects the footprint, §34.3.2; if so, record that instead) and rows Ground GND, Rail 5V, the two Paths on 5V and
    Loop C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR) → U1.GND → C_IN1.2. The Path on 5V from C_OUT1.1 to R_FB_TOP.1 names
    two stations and shows whole. The Loop and the Path from L1.2 name three or more and end in "…" (on the 1372 pt
    display, "Loop C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR) →…"); select the Loop: the detail pane's head gives its
    whole words. Select L1's footprint alone: expected "nets 5V, SW; parts L1". **Record** both scopes, the first
    one's rows, and which rows end in "…".
21. **A model edit shows within a second.** (Item 7.) With the window open on the whole file, in Terminal append a
    comment to `OWNER/flat/buck/buck.physics.star`, then to `OWNER/flat/buck/h2h_2026_11.star`.
    **Record:** whether the window redraws within about a second each time (state.json's `closure` changes), that the
    run strip's first line ends "STALE: the physics file changed since" and every check is grey with "(stale: physics
    changed)", and that the attention row "KiCad's rules are stale" appears (item 10's second half). Then:
    1. Append the line `this is not starlark (` to `buck.physics.star`. **Record:** the attention row (expected "The
       physics file has an error: load.syntax (error) at buck.physics.star:N: …") and that Requirements is empty.
       Take the line out again: the rows come back.
    2. Press **Check**, then in the PCB editor widen any track (Properties, do not save). **Record:** whether the
       checks turn grey with "(board edited since)" and the record line ends "the board was edited since" with no
       button pressed. (The window reads the live board when KiCad's modified flag changes; an edit to a board
       already marked modified shows at the next Check, §37.17.) Save nothing.
22. **A stale write is refused.** (Item 8.) Select Net(SW)'s `volts` row, type `13` in Value and a source, but before
    pressing **Set** append a comment to `buck.physics.star` in Terminal. Within a second the form says "the physics
    file changed since this edit began (…→…): Set will be refused as edit.conflict" and keeps your text. Press **Set**.
    **Record:** the red line under the form (expected `edit.conflict: …`), your text still in the form, that the file
    holds your comment and no `volts = 13`, and **Start again**, which binds the form afresh.
23. **Jumps.** (Item 9.) Select the row Path(SW:U1.SW>L1.1), press **Jump** in the detail pane (or double-click the
    row) with the scope taken from the PCB editor: **Record** whether the PCB editor zooms to U1 pad 2 and L1 pad 1
    and highlights SW. Press the schematic's **Physics window** (nothing selected), select the same row, press
    **Jump**: **Record** whether the schematic zooms to U1's SW pin. In the Findings tab, with a requirement still in
    the detail pane, click a pcbc row with a place once and press Return: **Record** that it jumps. Then pick From:
    KiCad DRC and jump to one of KiCad's findings on pcbc's copy. Back in Requirements, **Record** that the arrow keys
    go from row to row, onto a statement's inputs and past them.
24. **A window write reaches KiCad's DRC.** (Item 10.) Set Net(SW)'s `volts` to 13 with a source. Within 2 s,
    `OWNER/flat/buck/buck.kicad_dru`'s canary line should carry the physics closure's first 12 digits (state.json's
    `closure`). **Record:** that, and Inspect > Design Rules Checker > Run DRC: the canary message names the new
    physics hash. Then set it back to 12 with its old source, which **Use the source now** copies in.
25. **A second press raises the window and applies its scope.** (Item 11.) With the window behind KiCad, select SW's
    copper and press **Physics window** again. **Record:** whether no second window opened, the window came to the
    front, and its scope became SW's within about a second, with Requirements and its first row selected.
26. **Both editors.** (Item 13.) Select L1 in the schematic editor and U1 in the PCB editor. Press the schematic's
    **Physics window**: **Record** the scope (expected "parts L1"); press the PCB editor's: expected "nets …; parts U1".
27. **Locate pcbc after a restart; the window after the project closes.** (Items 14, 15.)
    1. If step 0.5 found pcbc without asking, rename `~/.cargo/bin/pcbc` aside for this step (or skip it). Press
       **Physics window**: the attention row "no pcbc binary at …" with **Locate pcbc** shows; locate the binary.
       Quit KiCad, start it, open `OWNER/flat/buck`, press **Physics window**. **Record:** that it opened its rows with
       no question (the path is in `pcbc.json` under KiCad's plugin settings). Put the binary back.
    2. With `OWNER/buck`'s window open, close the project in KiCad (File > Close). Expected within about a second: the
       attention row "No KiCad editor has this window's project open: …", and **Check** stops, its Activity row
       "stopped: KiCad has no board open (this window's project is …/owner/buck): nothing was done", never a
       traceback. Then open `OWNER/flat/buck` and its PCB editor (its board is also `buck.kicad_pcb`). Expected: the
       attention row "KiCad has another project open (…/owner/flat/buck), not this window's: …", and **Check**, **Sync
       rules**, **Jump** and **Pick pads in order** in `OWNER/buck`'s window each stop with "KiCad's open board is
       another project's (…/owner/flat/buck/buck.kicad_pcb), not this window's (…/owner/buck): nothing was done in
       either project". **Record:** the rows, the stops, and that neither project's `.pcbc/verify/live/` changed.
    3. Quit KiCad with the window open. Expected: the window closes within a second, and the log of the action that
       opened it (`$TMPDIR/pcbc-kicad/window-pcb.log` for the PCB editor's Physics window) has the line "the physics
       window ends: the KiCad that opened it (pid …) has quit".
       Start KiCad, open the project and press **Physics window**. **Record:** whether the old window closed, that
       log line, and whether the press opened a new window (not "handed to the project's physics window").

## The redesign's own items (docs/window-redesign.md, §37.17)

28. **Cancel.** On `OWNER/MaD_Edge` press **Check** and, while the run strip says step 2, press **Cancel**.
    **Record:** that the run stops within a second or two, Activity's row "cancelled at step 2 of 3", no `kicad-cli`
    left running (Activity Monitor), and that the verdicts and Findings are the previous Check's.
29. **A write during a Check.** Press **Check**; while it runs, Set a field. **Record:** that the Set is written at once
    (Activity), the run strip's second line says "queued: Check (after the write: …)", and the queued Check runs when
    the first ends.
30. **A request's round trip, as an agent beside you would make it.** In Terminal, write
    `OWNER/flat/buck/.pcbc/window.request/a-1.json` holding
    `{"schema": "pcbc.window.request/1", "id": "a-1", "action": "set", "key": "Net(EN).volts", "value": "3.3", "cite": "checklist step 30", "expect": "<closure from state.json>"}`.
    **Record:** `OWNER/flat/buck/.pcbc/window/response/a-1.json` going from queued or running to done, the Activity
    row "by a-1", and the Check that follows. Then write a-2 with `"action": "remove", "key": "Net(EN)"` and the new
    closure: **Record** that a-2's answer is `awaiting_owner` and the detail pane asks "A request asks: Remove
    Net EN, stated at buck.physics.star:N? …". Select another row, then select SW in KiCad and press **Physics
    window**: **Record** that the line "Remove waiting: a request's removal of Net EN needs your Remove or Keep" stays
    at the top, and that its **Review** brings the question back, with the scope the whole file again. Press **Keep**:
    a-2 is `declined`. Send the removal once more as a-3 and close the window without answering: **Record** that a-3 is
    `refused`, "the window closed before the owner answered".
31. **Sync rules' Apply is yours.** Press **Sync rules**. **Record:** the detail pane's list under "Sync rules will make
    these changes in KiCad's open project:", the warning below it that Ctrl+Z does not undo these changes and
    Discard Changes may not either, naming the project's `.kicad_pro` (§37.19), and that nothing is pushed until
    **Apply**.
    With the list waiting, select another row, then press **Physics window** in KiCad: **Record** that the line "Sync
    waiting: its changes to KiCad's open project need your Apply or Discard" stays at the top, and that its **Review**
    brings the list back. Send a request's `sync` (as in step 30, `"action": "sync"`), then press **Sync rules** again:
    **Record** that the request's answer goes from `awaiting_owner` to `superseded`, and that Activity says "asked by
    <id> at <time>: a newer Sync rules took its place before the owner answered" above the newer Sync's own row.
    **Discard** answers a request's sync `declined`.
32. **Accessibility.** With Accessibility Inspector (Xcode > Open Developer Tool) on the window: **Record** that the
    Check button's identifier is `pcbc.action.check`, Requirements is an AXOutline whose rows (AXRow) carry each
    cell's whole text, and the run strip's line (`pcbc.run`) holds its text as its value. Measured in-process in
    §37.17: buttons and text fields are exposed through their cells, which carry the ids.

When you are done, remove `~/Documents/KiCad/10.99/plugins/pcbc-kicad` if you do not want the buttons, and untick
Enable KiCad API if you want it off again; pcbc changes neither.
