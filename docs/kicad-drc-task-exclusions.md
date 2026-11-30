# KiCad upstream: the API's DRC task drops the user's DRC exclusions

An issue for KiCad's GitLab (`kicad/code/kicad`), ready to file. It is the KiCad half of
docs/rust-architecture.md §37.16. Not filed yet: filing it posts to a public tracker, so that is the owner's call.

---

**Title:** API: `StartDrcTask` drops every DRC exclusion whose violation that run does not report, and an API client
cannot put one back

**Version:** 10.99.0-6353-g0ef63a79e8 (macOS), the API's `StartDrcTask` / `GetDrcTaskResult`.

## What happens

An API client that runs DRC on the open board (`StartDrcTask`) changes the user's DRC exclusions. The task keeps only
the exclusions whose violation this run reports again; every other exclusion is removed from the board's design
settings. The PCB editor then writes the shorter list to `.kicad_pro` at the next save or close, including a close
with no unsaved changes and no save prompt. So the user loses exclusions without doing anything:

- an exclusion of a schematic-parity warning: the DRC dialog tests parity by default, but `StartDrcTask` does not
  unless `test_schematic_parity` is set, so the task never reports that violation;
- an exclusion whose violation no longer shows up: the check was set to ignore, or the condition is gone for now.

The client cannot undo this. `SetBoardDesignRules` with the old list puts the exclusions back in the design settings,
but marks the board modified (`onModified()`), and creates no marker. The next `RecordDRCExclusions` rebuilds the list
from the board's excluded markers and drops them again. That call comes at the next DRC task, and in the GUI at every
save and close.

## Reproduction (API only, headless)

`pcbc-kicad/tests/upstream_drc_exclusions.py <project.kicad_pro>` in the pcbc repository. It works on a copy of the
project. It uses only the API's messages (protoc output of `api/proto` at `0ef63a79e8`) and a small NNG client. Steps:

1. Add one exclusion to the copy's `.kicad_pro`: a `DRCET_SCHEMATIC_PARITY` marker on the board's first footprint
   (`items` = that footprint's KIID, `position` = its position, `marker_type` = `MT_DRC`, no layer).
2. `kicad-cli api-server --socket <s> <copy>.kicad_pro`, then `OpenDocument` the board. `GetBoardDesignRules` lists
   1 exclusion. Loading the board resolves it into an excluded marker (`ResolveDRCExclusions( true )`; in the GUI,
   `files.cpp:953`).
3. `StartDrcTask` with its defaults, polled with `GetTaskStatus` to `TS_COMPLETED`, then `GetDrcTaskResult`.
4. `GetBoardDesignRules`: 0 exclusions. `SaveDocument`: `.kicad_pro` holds `"drc_exclusions": []`.
5. `SetBoardDesignRules` with the old list: 1 exclusion, and the board goes `DMS_MODIFIED`. The next `StartDrcTask`:
   0 exclusions.

Output on a copy of a 4-layer board:

```
2. loaded: 1 exclusion(s) ['DRCET_SCHEMATIC_PARITY']
3. StartDrcTask: 25 violation(s), excluded_count 0
4. after the task: 0 exclusion(s)
   SaveDocument: .kicad_pro holds 0 exclusion(s)
5. SetBoardDesignRules with the old list: 1 exclusion(s), board DMS_MODIFIED
   the next StartDrcTask: 0 exclusion(s)
```

In the GUI the same happens with no save. Open a project whose `.kicad_pro` holds such an exclusion, run `StartDrcTask`
from an API plugin, and close the PCB editor: there is no save prompt, and `.kicad_pro` is rewritten without the
exclusion.

## Where (at 0ef63a79e8)

- `pcbnew/api/api_handler_pcb_tasks.cpp` (`DRC_TASK`): `m_board->RecordDRCExclusions()` and
  `m_board->DeleteMARKERs( true, true )` before the run (:257-258), then `m_commit->Push(…)` and
  `m_board->ResolveDRCExclusions( false )` after it (:366-367). The cancel path calls `ResolveDRCExclusions( true )`
  instead (:341), which keeps them.
- `pcbnew/board.cpp`: `ResolveDRCExclusions( false )` re-inserts only the exclusions a new marker matches (:595-648).
  `RecordDRCExclusions` rebuilds the list from excluded markers alone (:569-592).
- `pcbnew/pcbnew_config.cpp`: `SaveProjectLocalSettings` calls `RecordDRCExclusions` and then `SaveProject` (:160,
  :187). `PCB_EDIT_FRAME::doCloseWindow` calls it on every close (`pcb_edit_frame.cpp:1843-1846`), and
  `SavePcbFile` on every save (`files.cpp:1172`).
- `pcbnew/drc/drc_exclusion.cpp`: the key is the whole canonical `DrcMarker`, layer included for the types that store
  one (`pcb_marker.cpp:121-146`).

The dialog's DRC prunes the same way (`DRC_TOOL::updatePointers` → `ResolveDRCExclusions( false )`). There the user is
reviewing their own DRC. An API client's run is not that review, and the client has no way to opt out.

## Suggested fix

Let an API client run DRC without revising exclusions. For example, add a `StartDrcTask` field (say
`keep_exclusions`) under which the task ends as its cancel path does, `ResolveDRCExclusions( true )`. Every exclusion
whose items still resolve then keeps an excluded marker and stays in the list. That could also be the API's default,
leaving pruning to the dialog. A smaller alternative: `SetBoardDesignRules` resolves the exclusions it writes into
markers (`ResolveDRCExclusions( true )`), so a client can restore what a run dropped. That still marks the board
modified.
