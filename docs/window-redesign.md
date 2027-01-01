# The physics window, redesigned

Status: designed 2026-11-29. Build after the four bug-fix sessions working on `pcbc-kicad/` have landed (the window's
lifetime, DRC exclusions, a window acting on another project, layout). Build it on top of their commits.
Built 2026-11-29 (stages 1, 2, 3 and 5, and the headless halves of 4 and 6): docs/rust-architecture.md §37.17 records
what was built and what differs. pcbc's fast mode (decision 1) did not land on `remove-fast` before the redesign: the
redesign removed Full check and the board half of `check_unsaved` itself (§37.17), and pcbc's fast mode went on
2026-12-05, redone on main (§37.20). Open: the GUI pass in KiCad. At the owner's word,
the tree's columns in §1 C became Requirement | Required | Measured | Status | By, with no `:line` on a row (§37.17
item 10), and the window shows no check KiCad's DRC decides, such as a clearance (item 11). pcbc itself gives those no
verdict now (§37.18). Each row names its parts by their KiCad values. On the owner's narrowest display the tree's
Requirement column shows whole every statement of at most two stations that buck and the EdgeBoard state (§2 Parts by
their values, §37.21).

The owner's goal: "make the interface more user and AI friendly. Set physical parameters, view what has actually been
confirmed, and some context on its running progress. A good user interface that feels straightforward to use."

The design came from a workflow on 2026-11-29. Four readers covered the window code, pcbc's data, §34/direction and
AI drivability. Three designs were drafted (confirmation first, editing first, AI first). A judge took
confirmation-first as the base and grafted in the others' best ideas. The owner then made the decisions below. The
evidence behind it is the GUI pass of the same day (`pcbc-kicad/CHECKLIST.results.md`).

## Owner decisions (2026-11-29)

1. **One check in the window, of the live board.** Verify physics becomes the one button,
   **Check**. It runs `pcbc verify <project> --board <the live board's copy> --record-dir .pcbc/verify/live --json`
   (pcbc verify's one mode): the circuit from KiCad's export, plus KiCad's ERC, DRC and parity on an isolated copy under the
   compiled rules.
   - With one record, no two results can ever disagree.
   - pcbc itself drops its fast mode as well. The owner decided this on 2026-11-29, and it lands on branch
     `remove-fast` before this redesign, so `pcbc verify` has one mode.
   - Measured 2026-11-29, run time without lock wait: buck 4.2 s, MaD_Edge 8.7 s (fast was 0.3 and 0.5 s).
   - On buck, full judged 10 pass, 4 fail and 2 not checked. Fast judged 6 pass, 4 fail and 6 not checked.
2. **A request may write straight away.** A `set` or `add` request writes the physics file at once, under the same
   rules as the owner's own Set: a cited source for any number, `--expect` against the closure, and a log entry in
   Activity as `by request <id>`. Remove and Sync Apply stay owner-only.
3. **Re-check after every write.** After any write (by the owner or by a request), the window runs Check in the
   background. Writes made while a Check runs merge into one queued Check. §34.6 changes from "only the buttons write
   live records" to "the buttons and a window write".
4. **Status words are pcbc's own:** pass, FAIL, not checked and verified. Direction §8 reserves *verified* for checks
   that KiCad's DRC backs.

The `remove-fast` branch already does part of this:
- it removes Full check;
- Verify physics runs the one verify on the live board;
- `check_unsaved` keeps only its sheet half.

What this redesign adds to decision 1:
- **No KiCad DRC inside the owner's session.** The window stops running KiCad's DRC through the API; KiCad's DRC runs
  on pcbc's copy.
  - This removes the trigger of the exclusion loss: an API DRC task drops excluded markers, and KiCad then saves
    `drc_exclusions: []`.
  - DRC markers no longer appear on the open board. Jump still focuses each finding's items.
- **Unsaved edits.** A Check judges what the editor shows. "Unsaved" applies only to the sheet: pcbc reads the saved
  sheet and project, and the window shows a note when KiCad marks the sheet modified.
- **Records.** One record means no rule is needed for which record a verdict comes from.

## Three rules hold the design together

- **One document.** The window draws a single document, `pcbc.window.state/1`, built by a pure function
  `shim.state_doc`. The same dict is written to `.pcbc/window/state.json`, so the screen and the file cannot disagree.
- **One dispatcher.** Every button and every request file go through one `dispatch(request)`. There is one request
  format (v1): entry.py writes it too, and the old three-key reader goes. There is no fallback.
- **The window decides no status.** Each status word maps one to one from pcbc's `status`, its `by`, and freshness.
  The window's own arithmetic is limited to counting and to comparing two of its own documents.

## 1. Layout

The window has five regions. The top bar has three buttons and a filter; today's bar has ten controls.

```
┌ pcbc physics — buck ───────────────────────────────────────────────────────────────────────────┐
A│ [Check] [Sync rules] │ Scope: whole file [Whole file] │ [Add requirement…]  Show [All ▾]      │
B│ ! KiCad has no pcbc rules yet                                                    [Sync rules] │
├──────────────────────────────────────────────────────────────┬─────────────────────────────────┤
C│ [Requirements] [Findings 18 E · 60 W] [Activity]             │ D  DETAIL (follows selection)   │
│ Requirement / item        Status       By         Reason      │ Rail(VIN) · ripple_mv    owed   │
│ ▾ Path(SW:U1.SW>L1.1) :28   1 FAIL · 1 pass                   │ allowed ripple, peak to peak    │
│     current               FAIL         pcbc       U1.2->L1.1… │ number (mV) > 0                 │
│     topology              pass         pcbc       every link… │ owes rail.partial (warning)     │
│     amps                  2 A          statement  SPEC-buck 7 │ Value  [        ] mV            │
│     ▸ 9 inputs not stated                                     │ Source [                  ]     │
│ ▾ Rail(VIN) :14             1 verified, 1 not checked, 4 owed │   required: the value is a number│
│     clearance             verified     KiCad DRC + pcbc  …    │ Source now (statement): SPEC-…  │
│     tolerance             not checked  —          ngspice …   │   [Use the source now]          │
│     ripple_mv             owed         —          rail.partial│ [Set ⌘⏎] [Remove field] [Revert]│
│ ▸ Board :11                 nothing to check                  │                                 │
├──────────────────────────────────────────────────────────────┴─────────────────────────────────┤
E│ Verdicts: Check · live board, saved sheet and project · 18:13:56 · current                     │
│ 16 checks on 10 requirements: 10 pass (6 verified by KiCad) · 4 FAIL · 2 not checked · 8 owed · │
│ 18 errors, 60 warnings                                                                          │
└────────────────────────────────────────────────────────────────────────────────────────────────┘
```

While a Check runs, E becomes:

```
│ Check · step 4 of 6: KiCad DRC on pcbc's copy · 0.6 s (last run 1.2 s) [■■■□□□] (spinner) [Cancel] │
│ queued: Check (after the write to Rail(VIN).ripple_mv) · the previous verdicts stay until it lands  │
```

**A. Top bar**
- Check, Sync rules.
- The scope text with Whole file. Whole file is disabled when the scope is already the whole file. The pads hint goes
  in its tooltip.
- Add requirement….
- Show: All / Needs attention. Needs attention keeps FAIL, not checked, stale, owed, GAP and no-source items only.
- Labels never change.

**B. Attention list**
- `shim.banners` as today, each banner with its action button.
- First, while a Sync waits for the owner's answer: "Sync waiting: its changes to KiCad's open project need your Apply
  or Discard" [Review]. D follows the selection, so another row hides the review; this line stays whatever is selected,
  and Review brings the review back (the owner, 2026-12-26). While a request's Remove waits: "Remove waiting: a
  request's removal of <subject> needs your Remove or Keep" [Review], whose Review selects the statement, with the
  window widened to the whole file if its scope does not show it (the owner, 2026-12-28).
- After a push that changed what KiCad's router reads, an Apply's or a Set's: "Before routing, press OK in File > Board
  Setup or reopen the PCB editor: KiCad's router does not use the new rules until then" [Done] (the owner, 2026-12-30).
  KiCad's API does not say when Board Setup was OKed, so the line stays until Done, or until the PCB editor closes.
- At most `ERRORS_SHOWN` rows. Anything beyond goes into one row, "and N more: Show all", which lists them in D.

**C. Notebook, three tabs**
- **Requirements:** a native tree.
  - Statement rows open into checks (one per `verdicts.of` property), then facts (red or amber), then stated inputs
    (owed and GAP first, then set), then one closed node "▸ N inputs not stated" holding the absent fields.
  - Columns: Requirement/item | Status | By | Reason/source.
  - The statement row's By says "read-only" when that applies, in plain type: a narrow Requirement column cuts the
    end of its words first. The reason appears once, in D and in the tooltip, never in every cell.
- **Findings:** a native list.
  - Columns: Severity | From (pcbc / KiCad DRC / KiCad ERC) | Code | Requirement (its row's words, §2) | Measured vs
    limit | Text | Place.
  - A From filter. Double-click or Return jumps.
  - Every row comes from the one Check record, so its header names the record's time and nothing else.
- **Activity:** one row per press, request, write, refusal or stop.
  - Columns: Time | By (owner / request id) | Action | Result | Took.
  - It replaces the single notes slot and the status-bar timing that every poll used to overwrite.

**D. Detail pane**
- A Simplebook inside a ScrolledWindow, with one page per kind of selection: Check, Input (the Set form), Statement
  (with an inline Remove confirm), Finding, Add form, Sync review, All file errors.
- A page wider than the pane scrolls sideways. At 1372 pt the widest Add form, Pair's, fits only while the pane needs
  no vertical scroller. When attention lines shorten the pane (the EdgeBoard's do), the scroller takes its width and
  Pair's form scrolls sideways; so do the widest forms in a narrower window or with the sash dragged right. The Add
  page's kind menu is as wide as the page, so a long offer cuts its own words rather than widening the page.
- The pane is as wide as the page shown. A wider page left hidden, such as an Add form after Cancel, widens no other.

**E. Run strip**
- Line 1 names the record behind the verdicts, or shows progress while a Check runs.
- Line 2 gives labelled counts. After a run it reads, e.g., "done 18:13:57 in 4.2 s (circuit 0.9 s · KiCad ERC 0.9 s
  · KiCad DRC 1.2 s · judge 0.1 s) · since the previous Check: Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) · current
  pass → FAIL".
- E replaces `wx.StatusBar`, which draws itself on macOS.

**Tabs and placement**
- Tabs never switch by themselves. A Physics window press selects Requirements and the first row in scope.
- The window shows at once on the first press, with E running, rather than staying hidden until the check ends.
- It is placed on the screen of the pointer, inside that screen's visible area. Dialogs open over the window.
- The splitter sash starts at 68 % of the window's width (`SASH`), and the owner's drag is kept for the session.
- The tree's widths are set for the owner's narrowest display, 1372 pt wide (§2 Parts by their values). Every column
  can be widened.

## 2. Status vocabulary

Every meaning is carried by a word. Colour only repeats the word, so accessibility, agents and colour-blind readers
get the same information.

Colours: RED (190,30,30), AMBER (160,100,0), GREY (130,130,130) and GREEN (0,122,61). Dark-mode variants are chosen
with `wx.SystemSettings.GetAppearance().IsDark()`.

**Check rows**

| pcbc says | Status | Colour | By |
|---|---|---|---|
| pass, `by` includes kicad, fresh | verified | green bold | KiCad DRC + pcbc |
| pass, pcbc only | pass | green | pcbc |
| fail | FAIL | red bold | pcbc / KiCad DRC + pcbc |
| not_checked | not checked | grey | — |

- The Reason cell is pcbc's sentence, word for word. For a pass, e.g., "at most 2.134 nH (at least 1.793) against
  2.37 nH". For a FAIL, the measured value against the limit. For not checked, pcbc's reason.
- When the evidence measured nothing, a verified row's detail says so ("no KiCad DRC violation names VIN; no margin
  measured").
- **Stale.** Grey italic plus "(stale: physics changed)" when pcbc's `stale` is set, or "(board edited since)" when
  KiCad's board-modified state or the live board's sha differs from the record's. A stale check is never green.

**Statement rows** show counts, never one verdict: "1 FAIL · 1 pass", ", 4 owed", ", 1 GAP", coloured by the worst
item. "nothing to check" (grey italic) when `verdicts.of` is empty. "not checked yet" when no record exists.

**Parts by their values.** A statement row says its requirement in words, and each part it names carries its KiCad
value in parentheses at its first mention:
- "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)";
- "Loop C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR) → U1.GND → C_IN1.2";
- "Under U1 (TPS54202DDCR)".

A statement that names only nets has no values: "Rail VIN", "Net SW". A part is said bare when its value is empty, `~`
or its own reference, or when the saved sheet's circuit does not hold it. A second statement on the same subject keeps
pcbc's number at the end: "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) #2". The values are `spec show`'s `parts`,
read from the KiCad schematic, so nobody types them (§34.3.3).

The same requirement says the same words everywhere: its row, the detail pane's heads, Findings' Requirement column, the
Finding page ("requirement: Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)", then its key and place), the done line and
Activity. A change is worded when the Check lands, by the parts of the documents before and after it, so a removed
statement still names its parts' values. On a 1372 pt display the tree's Requirement column holds 323 pt of words in a
statement's row (the owner, 2026-12-03): every statement of at most two stations that buck and the EdgeBoard state, the
longest the Path on SW above, a read-only one too, as its mark is in By (§1 C). A longer row ends in "…", and the detail
pane's head gives the whole words: a chain of three stations or more, such as the Loop above, a numbered second
statement, or a Path on a long hierarchical net. The chains and the numbered statement keep the kind, the net and the
first part with its value. The hierarchical Path cuts inside that value. Findings' Requirement column is narrower: it
ends in "…" the same way and cuts sooner, inside the first part's value: "Path on SW: U1.SW (…". The Statement page
lists the statement's parts, one per line, the description only when the symbol has one:
"U1  TPS54202DDCR — 4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6".

**Input rows**

| State | Status | By | Reason |
|---|---|---|---|
| set | the value with its unit | own · statement (italic: only the statement's source covers it) · none (amber) | the citation, or "spec.no_source (W)" |
| owed | owed (amber bold; red when the fact it owes is an error, e.g. path.no_temp_rise) | — | the owed fact (W/E) |
| GAP | GAP (red) | — | spec.gap (E) |
| absent | inside "▸ N inputs not stated" (grey) | | |

**Record line** (E line 1): "Verdicts: Check · live board, saved sheet and project · <record time> · <current |
STALE: the physics file changed since | the board was edited since>".

**Counts** (E line 2): each count has its own noun, so checks and requirements are counted apart. (Today's summary
reads "10 requirement(s), 6 pass …".)

## 3. Editing

Everything happens inline in D, with no modals. Each write is one pcbc verb with `--expect`, followed by the rules
write and then a queued Check (decision 3).

**Opening a field**
- Selecting an input row shows the Input page. Return, double-click or starting to type focuses Value.
- Selecting a row, in Requirements or Findings, leaves the keyboard in its list: the arrows go on, and Return acts on
  the row. Only a form the owner opens (Add requirement…) takes it.
- The page shows the field's doc, its type and range from `schema` (e.g. "number (mV) > 0"), and a state chip (e.g.
  "owes rail.partial (warning)").
- **Value:** a TextCtrl with the unit as a fixed label. Bool and one-of fields get a Choice built from the schema.
  List, dict, Points and draws fields get a multi-line TextCtrl holding the Starlark text. Value is prefilled when the
  field is set, and left empty when it is owed, GAP or absent.
- **Source is never prefilled** (§34.3.4: a citation never stays on a number it did not support). "Source now (own |
  statement): …" is shown with a [Use the source now] button, which copies it in as a deliberate act.
  - "required: the value is a number" appears when the field holds a number.
  - Set stays disabled until Source holds text.
- GAP appears only where `lang.physics.gap` allows it. Remove field appears only when the field is not absent.
- Keys: ⌘⏎ = Set, Esc = Revert.
- A field under "not stated" opens the same page, so setting it adds the field.

**The closure**
- The closure sha is captured when the page binds to a field, i.e. the rows the owner saw.
- A poll reload re-binds a clean form.
- If a reload brings a new closure while the form has unsent text, the text is kept and an amber line says: "the
  physics file changed since this edit began (ad03… → 1f2e…): Set will be refused as edit.conflict [Start again]".

**Refusals and results**
- A refusal shows inline in red under the form, and the typed text is kept.
- After a write, an Activity row reads, e.g., "Set Rail(VIN).ripple_mv = 50 mV · written buck.physics.star:14; rules
  written; pcbc:* pushed; Check queued".
- The tree updates in place and keeps selection, expansion and scroll.
- When the queued Check lands, E line 2 shows that statement's before → after.

**Add requirement…** shows the Add page in D:
- A Kind choice, with the scope's offers listed first, and the kind's doc wrapped to the pane.
- Stations in a native ListBox with Up, Down and Delete, plus an entry box and the Pick pads in order toggle.
- A field grid generated from `lang`, with required and fact-owing fields first, each with its unit. Empty rows are
  not sent.
- Source, then [Add] [Cancel].

**Remove requirement** (Statement page): an inline confirm, "Remove Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH), stated at buck.physics.star:28? The
commit gate reports baseline.requirement_removed (W)." [Remove] [Keep].

**Sync review** (D page):
- "Sync rules will make these changes in KiCad's open project:", then the list.
- "Board Setup changes are saved with the project when KiCad next saves its settings, even if you discard the board's
  edits, and Ctrl+Z does not undo them." (Measured in the 2026-11-29 GUI pass.)
- [Apply] [Discard]. Apply pushes the list it was pressed on and no other.
- A newer Sync's list takes an unanswered one's place. One that has nothing to push closes it, and D goes back to the
  selected row.
- `sync_rules` splits into plan() and apply(), and the approve callback goes.

**Unchanged:** Create physics file, Accept and Locate pcbc stay as attention-row actions. Locate keeps the native
FileDialog, opened through `CallAfter` so that AXPress returns. It is the only modal left.

## 4. Progress and concurrency

**Threads**
- **IPC thread:** owns the one pynng client, and the client wrapper asserts that ownership. It runs every KiCad call:
  the live board text, Jump, pick polling, the rules push and the modified-state reads.
- **Work thread:** runs pcbc. It handles Check (Popen, with progress lines read from stderr) and the writes.
- **Read thread:** runs `spec show` after a file change, so a model edit still shows within 1 s while a Check runs.
- **UI thread:** draws only from documents posted by `wx.CallAfter(render, doc)`. Its `POLL_S` timer checks the
  parent pid, takes requests, stats files and ticks the elapsed time. It makes no IPC or subprocess calls.
- **Queue:** presses that arrive mid-run queue as one "queued: Check". Duplicates and writes merge into it. Cancel
  and select act at once.
- **While busy:** Check and Sync are disabled. Writes stay enabled and queue a Check. Selection, filters, reading and
  Jump stay enabled.

**Steps**

| Action | Steps |
|---|---|
| Check | reading the live board from KiCad → circuit (KiCad's netlist export) → judging the board → KiCad ERC on pcbc's copy → KiCad DRC on pcbc's copy → reading the rows again |
| Sync rules | compile --write-rules → KiCad reads the rules → plan → waiting for your Apply → push → reading the rows again |
| A write | pcbc spec … → rules write → reading the rows again → Check queued |

- pcbc gains `verify --progress`, which prints one line on stderr as each phase starts. The phases are those the
  record already times: load, circuit, judge, kicad.erc, kicad.drc, refill. The records are unchanged (§32.8).
- The Check's steps are the board read plus those phases.
- **Display:** a Gauge that advances one step at a time (never a made-up percentage), and an ActivityIndicator
  spinning inside the step.
- **Label:** "Check · step i of n: <name> · <elapsed> (last run <t>)". "Last run" is the same phase's time in the
  previous record's `timing_ms`, or "(no earlier run)".
- **Cancel:** Popen in its own process group, and Cancel terminates the group, KiCad CLI children included. The
  previous record survives, because the record is written to a staging folder and renamed into place under an flock.
  Activity logs "cancelled at step i of n".
- **After a run:** each check whose status changed carries a "changed" marker until the next run. `shim.changes`
  compares (key → status) between two documents and words each change, its requirement as §2 says it.

## 5. AI surface

The model's required path stays the CLI's JSON (§34.0, §34.6). The window's surface is for an agent working beside
the owner.

**`.pcbc/window/state.json`.** Written atomically (temp file, then rename) on every change and at each step, with
`seq` increasing:

```json
{"schema":"pcbc.window.state/1","seq":412,"pid":5123,"project":"…/flat/buck","closure":"ad03cfbe…","editor":"pcb",
 "scope":{"nets":[],"pads":[],"parts":[],"text":"whole file"},
 "ui":{"tab":"requirements","selected":"Rail(VIN).ripple_mv","filter":"all","page":"input"},
 "record":{"file":".pcbc/verify/live/record.json","at":"2026-11-29T18:13:56","fresh":"current|stale_physics|board_edited"},
 "counts":{"requirements":10,"checks":16,"pass":10,"verified":6,"fail":4,"not_checked":2,"owed":8,"gap":0,"no_source":0,"errors":18,"warnings":60},
 "attention":[{"key":"rules.absent","text":"KiCad has no pcbc rules yet","action":"sync"}],
 "parts":{"L1":{"value":"15uH","description":"15uH 20% shielded power inductor 7x6.6 mm"},"U1":{"value":"TPS54202DDCR","description":"4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6"},…},
 "requirements":[{"key":"Path(SW:U1.SW>L1.1)","subject":"Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)","at":"buck.physics.star:28","editable":true,"read_only":null,"rollup":"1 FAIL · 1 pass","facts":[],
   "checks":[{"key":"Path(SW:U1.SW>L1.1)#current","status":"fail","word":"FAIL","by":["pcbc"],"reason":"U1.2->L1.1 fail: 0.5 mm narrowest against 0.781437 mm","measured":{"value":0.5,"unit":"mm"},"limit":{"value":0.781437,"unit":"mm"},"fresh":"current","findings":["p:3c9a1f"]}],
   "inputs":[{"key":"Path(SW:U1.SW>L1.1).amps","state":"set","text":"2","value":2,"unit":"A","source":{"text":"SPEC-buck item 7 …","from":"statement"},"owes":null,"cite_required":true,"gap_allowed":false,"editable":true}]}],
 "findings":[{"key":"p:3c9a1f","from":"pcbc","severity":"fail","code":"judge.width","req":"Path(SW:U1.SW>L1.1)","subject":"Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)","property":"current","measure":"0.5 mm against 0.781437 mm","physics":"buck.physics.star:28","jump":["4b45e822-…"]}],
 "busy":{"request":"k-17","action":"check","step":5,"of":6,"name":"KiCad DRC on pcbc's copy","elapsed_ms":620,"last_ms":1170,"cancellable":true,"queued":["check"]},
 "question":null,
 "last":{"action":"check","request":"k-16","ended":"…","ok":false,"timing_ms":{"board":30,"circuit":893,"kicad.erc":876,"kicad.drc":1171,"total":4210},"changes":[{"key":"Path(SW:U1.SW>L1.1)#current","was":"pass","now":"fail","text":"Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) · current pass → FAIL"}]},
 "activity":[{"at":"…","by":"owner","action":"Check","result":"…"}],
 "accepts":["window","select","check","sync","cancel","jump","set","add","remove","accept","init"]}
```

`parts` is `spec show`'s: every part the physics file names, by reference, with its KiCad value and description. A
requirement's `subject` is its row's words, each part with its value (§2 Parts by their values); a finding's `subject`
is its requirement's words (null when it names none), and each of `last.changes` carries its `text`, the words the
done line and Activity say. An agent reads what the owner reads.

**Stable keys**

| Kind | Key |
|---|---|
| statement | `Rail(VIN)` |
| check | `Rail(VIN)#clearance` |
| input | `Rail(VIN).ripple_mv` |
| pcbc finding | short hash of code \| req \| property \| first place uuid |
| KiCad finding | short hash of error_type \| sorted item uuids |

The same key is the tree item, the `select` target and the state.json key.

**Requests.** `.pcbc/window.request/<id>.json` holds `{"schema":"pcbc.window.request/1","id","action",…}`:
- `window{editor,scope}`, `select{key,tab}`, `check`, `sync`, `cancel`, `jump{key}`
- `set{key,value|"GAP"|"-",cite,expect}`, `add{statement,positionals,fields,source,expect}`, `remove{key,expect}`
- `accept`, `init`

A request's set, add and remove go through the same Session methods as the buttons (decision 2).

**Responses.** `.pcbc/window/response/<id>.json` holds `{"id","state":"queued|running|done|refused|awaiting_owner|declined|superseded|cancelled","said","facts":[…],"state_seq"}`.
- It is rewritten at each transition.
- A request the window cannot read is answered "refused" with the reason. Nothing is dropped silently.
- Sync Apply and a Remove confirm are owner-only: such a request sets `question` and answers `awaiting_owner`.
  One question waits at a time: when a newer one takes its place, the requests of the one before are answered
  `superseded`. `question` says who asked it and when, as its Activity row does (`asked_by`, `asked_at`).
- A window that closes answers every request it has begun to answer and not finished: one queued, or waiting for the
  owner, `refused`; one running, `cancelled`, since whether it finished is not known. A request it had not taken yet
  is answered by the next window.

**Accessibility**
- Native controls only, so rows and cells are AXRow/AXCell and carry the full string even when the screen cuts it
  off.
- E's lines, the detail reasons and Show all are read-only TextCtrls, so their text sits in AXValue.
- No button handler opens a modal, so AXPress returns at once.
- `ax(win, ident, label)` sets `accessibilityIdentifier` and `accessibilityLabel` on `GetHandle()` through
  ctypes/objc, and also SetToolTip, which shows as AXHelp. wx sets neither.
- The ids:
  - top bar: pcbc.action.check, .sync, .add, pcbc.scope.whole, pcbc.filter
  - attention list: pcbc.attention.N, .N.action
  - tables: pcbc.requirements, pcbc.findings, pcbc.findings.from, pcbc.activity
  - detail: pcbc.detail.value, .source, .use_source, .set, .gap, .remove_field, .revert, .jump, .remove, .apply,
    .discard
  - run strip: pcbc.run, pcbc.run.cancel
- A new §34.3.5, the agent guide:
  - read state.json;
  - to change physics, write set/add/remove with `expect` = closure and wait for the response;
  - to check, write `check` and poll the response;
  - the id table.

## 6. Widgets

Verified read-only in the plugin venv (wx 4.2.5, wxWidgets 3.2.9 osx-cocoa): `wx.ListCtrl` is wxGenericListCtrl,
which draws itself and is invisible to accessibility. `wx.dataview.DataViewCtrl` is native (wxCocoaOutlineDataSource,
wxNSTableView).

| Part | Widget |
|---|---|
| Frame and layout | Frame / Panel / BoxSizer; a SplitterWindow between C and D |
| Requirements | `wx.dataview.DataViewCtrl` over a `PyDataViewModel` keyed by stable keys. GetAttr returns `DataViewItemAttr` (text colour, bold, italic). Updates come from a pure `shim.tree_diff` through ItemAdded/ItemChanged/ItemDeleted, never Cleared(). |
| Findings, Activity | `wx.dataview.DataViewListCtrl` |
| Tabs | `wx.Notebook` (NSTabView) |
| Filters | `wx.Choice` (NSPopUpButton) |
| Detail pane | Simplebook in a ScrolledWindow; StaticText.Wrap, TextCtrl, Choice, ListBox, Button, FlexGridSizer |
| Run strip | Gauge + ActivityIndicator + read-only TextCtrl + Cancel |
| Threads | threading.Thread and queue.Queue; `wx.CallAfter` as the only path from a thread to wx; subprocess.Popen |

Not used, because wx draws them itself and accessibility cannot see them: wx.ListCtrl, wx.grid, wx.propgrid,
wx.TreeCtrl and HtmlWindow. Also not used: wx.Accessible (MSAA only), WebView (§34.3.1 rejected a browser page), and
InfoBar (one message at a time).

## 7. Removed

- **The window's KiCad DRC task through the API**, and with it the DRC markers it left on the open board. (Full
  check and the board half of `check_unsaved` leave too, §37.17.)
- **Both wx.ListCtrls,** with PHYSICS_COLUMNS, FINDING_COLUMNS and draw()'s delete-and-reinsert of every row.
- **Dialogs:** SetDialog, AddDialog and its free-text field box, approve()/listing(), the Remove and refused-write
  MessageBoxes, modal() and ask().
- **Buttons from the bar:** Set…, Remove, Jump and Locate pcbc. Pick in order moves into the Add form, Locate into
  its banner, and Set, Remove and Jump into D plus double-click.
- **The single notes slot and the wx.StatusBar.**
- **Per-cell noise:** "[read-only: …]" in every cell, and the "(owed)/(absent)/(GAP: …)" suffixes.
- **shim formatting:** field_line, _verdict's joined string (which dropped pcbc's reason) and summary()'s sentence.
- **Busy handling on the UI thread:** wx.BusyCursor, checks run on the UI thread, and the hidden first frame.
- **Tab switching** by `ran()`, and the old three-key request reader.

## 8. Rules kept

- §34.3.1: pcbc decides and the window shows. The new verdict data is pcbc output, and no checker sentence is parsed.
- §34.3.4: pcbc is the one writer. `--expect` is captured when the field binds, and the rules write follows every
  write.
- Question 6: a number needs a citation, and a citation is never carried silently onto a new number.
- The four field states stay distinct, and GAP is offered only where physics.gap allows it.
- §34.6: "live board, saved sheet and project" stays, and records go only to `.pcbc/verify/live`. Decision 3 widens
  who may start a record.
- One window per project: the flock, the request folder, entry.main and POLL_S stay.
- wx 4.2.5 only, with no download. The layering stays: shim pure, flows/session without wx, window.py wx only.
- Nothing touches the owner's project: new files go only under `.pcbc/window/`, and no markers are left on the board.
- No stop is dropped: every stop goes to E/D, Activity, the response file and the last stderr line.
- Errors state facts, not advice (§7b).

## 9. Build order

Each stage is small and tested on its own. Stages 1-3 need no GUI.

1. **shim, pure (~1 day).** state_doc, status_word, rollup, counts, changes, finding_key, tree_diff, read_request v1
   and response_doc, with unit tests and mutation-harness entries (control run first). Wire the current window to
   write state.json and to answer requests. This stage alone makes today's window readable without OCR.
2. **pcbc, Rust (~0.5-1 day).**
   - `spec show` passes through each verdict's `checker`, its evidence numbers (measured/limit/unit) and `by`, plus
     the record's time and board-lines sha.
   - Add `verify --progress`.
   - Rust tests; update the §34.3.3 table.
3. **engine, no wx (~1-1.5 days).**
   - flows: one `check()` (full, live board), `on_step` and a cancel token, `run_pcbc` on Popen in a process group,
     and `sync_rules` split into plan/apply.
   - session: dispatch(request), the queue with merging, the IPC/work/read threads, the ownership assert, owner-only
     questions and response files.
   - Tests with the fake client: steps in order, cancel, merging, refused requests, owner-only Apply.
4. **GUI spike (0.5 day, go/no-go).** A DataViewCtrl model on flat buck (95 fields) and MaD_Edge, plus `ax()`. Read
   the AX tree back and confirm AXRow/AXCell, where the identifier lands, and whether attribute colours apply.
5. **window.py rebuild (~2 days).** Regions A-E, the tree model on tree_diff, the D pages, Findings and Activity,
   the run strip, and no modals.
6. **Acceptance and docs (~1 day).**
   - Rewrite CHECKLIST.md, adding progress, Cancel, the request round trip, the AX ids and owner-only Apply.
   - A GUI pass by an agent that uses only state.json and AX.
   - Re-measure Check on buck and MaD_Edge, a model edit shown in ≤ 1 s, and a window write reaching the rules in
     ≤ 2 s.
   - Rewrite §34.3, add §34.3.5, update direction §8's wording if it names Verify physics, and write the §37 as-built.
