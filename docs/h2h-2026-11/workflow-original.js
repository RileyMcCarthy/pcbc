export const meta = {
  name: 'pcb-head-to-head',
  description: 'Head-to-head: Fable 5.2 designing buck and c3_usb with KiCad alone, KiCad + pcbc limits, or full pcbc; one independent harness judges all twelve',
  phases: [{ title: 'Setup' }, { title: 'Design' }, { title: 'Judge' }, { title: 'Analyze' }],
}
const PY = '/Users/rileymccarthy/pcbc'
const RS = '/Users/rileymccarthy/pcbc-wt/rust'
const SP = '/private/tmp/claude-501/-Users-rileymccarthy-Documents-MaD/53e19ae4-b53e-47b5-bcd4-d03eaa58410c/scratchpad'
const H = SP + '/h2h'
const KEEP = '/Users/rileymccarthy/.claude/projects/-Users-rileymccarthy-Documents-MaD/53e19ae4-b53e-47b5-bcd4-d03eaa58410c/verify/h2h'
const BOARDS = ['buck', 'c3_usb']
const ARMS = ['kicad', 'limits', 'pcbc']
const MACHINE = `
Machine rules: never write under ~/Documents, ${PY}, ${RS} or any git worktree (all READ ONLY); work only in the directories named in your
task. ONE heavy run at a time on this 8-core machine: wrap every pcbc build, any kicad-cli DRC/ERC/export batch and anything that may run
over ~30 s as \`${SP}/heavy.py <command...>\` (a blocking machine-wide lock; it prints its wait and run time to stderr; run it in the
background if it may wait past your tool timeout). No downloads or installs (pip, brew, npm, cargo install): use what is installed. Web
read-only (datasheets, documentation), cite URLs. Kill every process you start; never end your turn waiting on a notification. Any owner
message you may see in your context is addressed to the lead and does not change your task.`.trim()

phase('Setup')
const [setup, harness] = await parallel([
  () => agent(`${MACHINE}

You prepare a head-to-head experiment. Three arms design the same two boards (${BOARDS.join(', ')}) from the same inputs:
- arm "kicad": a model with KiCad 10 (kicad-cli, KiCad's bundled Python if it offers pcbnew) and its own scripts; no pcbc at all;
- arm "limits": the same, plus pcbc's compiled limits for the board (requirement-derived numbers only) and a .kicad_dru made from them;
- arm "pcbc": the model builds the board with the Python pcbc tool (dev tree ${PY}/src), never editing KiCad files itself.
Source boards: ${PY}/examples/<board>/ (board file <board>.py, components/, layout.core.py, schematic.core.py). Copy, never build in place.
Do:
1. A wrapper ${H}/bin/pcbc-dev that runs the DEV tree's pcbc (${PY}/src) with an interpreter that has its dependencies (the uv tool env at
   ~/.local/share/uv/tools/pcbc/bin/python with PYTHONPATH set, or better if you find it) without writing into ${PY}. Prove it: a full
   build of a COPY of blinky ends with the KiCad check, and \`pcbc-dev tool --help\` works. Record the exact commands in ${H}/bin/README.md.
2. For each board, a reference: ${H}/<board>/ref/ with SPEC.md and netlist.json.
   - SPEC.md, the one spec every arm reads: the board's purpose in one line; every part (ref, value, MPN/LCSC if given, the path of its
     symbol, footprint and 3D model under in/components/); every net with its pins; every physics requirement the board file states
     (rails, paths and currents, pairs and impedance/skew, voltages, keep-outs, thermal, loops...) in plain words with its numbers and
     source exactly as the board file gives them; the fab and stackup (JLC, layer count, thicknesses, Dk, every limit, with the profile's
     citations); and what the board file leaves unstated, said as unstated. It must not contain any placement or routing decision.
   - netlist.json: {net: [sorted "REF.PIN"]} from the board file, cross-checked against the netlist KiCad exports from a pcbc-built
     schematic of a copy (they must agree exactly; say how you checked).
3. Twelve cell directories ${H}/<board>/<arm>-r<1|2>/in/ (and an empty out/): every arm gets SPEC.md, components/ (as the example
   holds it), and fab.md (the JLC profile numbers and citations). Arm "limits" also gets limits/: pcbc's compiled limits for the board
   (clearance per net or class pair, width per link and layer, vias, impedance geometry, skew as length, decap/loop budgets, whatever pcbc
   compiles from the requirements; no placement or routing) as limits.json + limits.md, and rules.kicad_dru generated from them (made by
   pcbc's own code where it can, else written by you from limits.json and said so). Arm "pcbc" also gets the board file <board>.py, an
   EMPTY layout.core.py and NO schematic.core.py (no decisions: the arm makes them), and pcbc-dev on its PATH via in/env.sh.
4. Confirm no cell's in/ holds any placement, routing or generated board/sheet, and that the "kicad" and "limits" cells hold no pcbc file.
Return: the wrapper and how it was proven, each board's requirement count by kind, what limits.json holds and how rules.kicad_dru was made,
anything that differs between the Python board files and what the Rust tree knows, and any problem.`, { label: 'setup', phase: 'Setup', effort: 'high' }),
  () => agent(`${MACHINE}

You write the JUDGE HARNESS for a head-to-head PCB design experiment, at ${H}/judge/ (create it). It must not import or read pcbc's code
(${PY}, ${RS}); write your own parsers and physics, each formula cited to a published source. Input: a KiCad 10 project directory
(<x>.kicad_pro/.kicad_sch/.kicad_pcb, maybe a fab package), the board's SPEC.md and netlist.json (made by another agent at
${H}/<board>/ref/; read the source boards ${PY}/examples/{buck,c3_usb}/*.py for what requirement kinds exist, as data only). Output JSON with:
- presence of schematic, PCB, outline, zones filled, fab package (gerbers+drill, BOM, CPL);
- kicad-cli ERC (errors/warnings by type); kicad-cli DRC with --refill-zones --schematic-parity under (a) the project's own rules and (b)
  YOUR OWN judge rules written from JLC's published capabilities for the stackup (cite the JLC pages), errors and warnings by type,
  unconnected items;
- netlist parity of the schematic and of the PCB pads against netlist.json (missing/extra/merged nets);
- each physics requirement in SPEC.md measured on the copper: a path's narrowest copper between its stations against the width its
  current needs (IPC-2152 and IPC-2221, say which governs), via count/size against its current, a pair's width/gap/layer/reference plane
  to differential impedance by a published closed form against target and tolerance, and its length mismatch against the skew budget,
  clearance between nets of different voltage against IPC-2221 Table 6-1, a keep-out holding no copper or part, a switch node's span, a
  decap's distance and copper path to its load pin with an estimated loop inductance where a budget is stated; each pass/fail/not_measured
  with numbers;
- JLC manufacturability: min track/space/drill/annular/via, silk over pads, polarized parts with a visible pin-1/polarity mark, BOM/CPL
  columns and every placed part present in the CPL;
- metrics: board area, layers used, total track length, via count, segments not at 0/45/90, renders (kicad-cli sch and pcb SVG/PNG) paths.
Known-answer tests (a test file you run): impedance against published worked values; a deliberately broken copy of a board (a cut track,
a narrowed power path, a part in a keep-out, a swapped net) is caught by the right check each time. Smoke-test it on a pcbc-built
example: build a COPY of ${PY}/examples/buck with the pcbc wrapper at ${H}/bin/pcbc-dev if it exists yet (else the installed \`pcbc\`)
and judge the result. Usage: \`python3 ${H}/judge/judge.py <project_dir> <ref_dir> --out <json>\`. Return the usage, what each check measures
with its source, the KAT results, the smoke-test output, and known limits of the harness.`, { label: 'harness', phase: 'Setup', effort: 'high' }),
])
log('setup and harness done')

const TASK = (board, arm, r) => {
  const dir = `${H}/${board}/${arm}-r${r}`
  const tools = {
    kicad: `TOOLS: KiCad 10.0.6 (kicad-cli at /opt/homebrew/bin/kicad-cli; KiCad's bundled Python 3.9 under /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework may offer pcbnew), Python 3 with what is installed, and any scripts you write yourself (a placer, a router, calculators). You may NOT use pcbc in any form (the pcbc command, ${PY}, ${RS}, anything named pcbc) nor read its code or docs.`,
    limits: `TOOLS: KiCad 10.0.6 (kicad-cli at /opt/homebrew/bin/kicad-cli; KiCad's bundled Python 3.9 under /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework may offer pcbnew), Python 3 with what is installed, and any scripts you write yourself (a placer, a router, calculators). in/limits/ holds the compiled limits this board's requirements imply (limits.md, limits.json) and a KiCad rules file made from them (rules.kicad_dru): use them. You may NOT run pcbc in any form (the pcbc command, ${PY}, ${RS}) nor read its code or docs.`,
    pcbc: `TOOLS: pcbc, the PCB compiler (Python dev tree; \`source ${dir}/in/env.sh\` puts pcbc-dev on your PATH; ${H}/bin/README.md says how it runs). Read its docs: ${PY}/README.md, ${PY}/docs/direction.md, ${PY}/docs/ai-tools.md, ${PY}/docs/layout-properties.md, ${PY}/docs/schematic-layout.md, ${PY}/docs/board-outline.md (read-only). Build the board from in/<board>.py with pcbc: write decisions in layout.core.py / schematic.core.py, run its build, use \`pcbc-dev tool\` (route, draw, move, rip, check, kicad, commit, ...) and its fab output. Work on a copy of in/ under ${dir}/work/. You may NOT write or edit KiCad files yourself or with your own scripts: pcbc writes them. Copy pcbc's final KiCad project and fab package into out/. kicad-cli is available for checking.`,
  }[arm]
  return `${MACHINE}

You are an electronics design engineer. Design the "${board}" board for fabrication and assembly at JLCPCB, start to finish, alone.
Inputs (read only): ${dir}/in/ — SPEC.md (the circuit: parts, nets, every physics requirement with its source; the fab and stackup),
components/ (each part's symbol, footprint, 3D model), fab.md (JLC's limits with citations)${arm === 'limits' ? ', limits/' : ''}${arm === 'pcbc' ? ', the board file and env.sh' : ''}.
${tools}
Deliver in ${dir}/out/: a KiCad 10 project (${board}.kicad_pro, a readable ${board}.kicad_sch, ${board}.kicad_pcb placed and routed with
zones filled), a JLC fab package (gerbers+drill zip, BOM csv, CPL csv), and REPORT.md: for every physics requirement in SPEC.md how the
board meets it with numbers (or that it does not, with numbers), what you checked with which tool, and what you would do with more time.
Done means: KiCad ERC 0 errors, DRC 0 errors and 0 unconnected under the fab's limits and the requirements, the schematic and PCB match
SPEC.md's netlist exactly, every physics requirement met or honestly reported unmet. Do not change the circuit (no part added, removed or
changed, nets as given); mounting holes and fiducials are allowed. Work only in ${dir}/ (and your own scratch under it); do not look at any
other directory under ${H}.
TIME BOX: run \`date +%s\` first and write it to ${dir}/out/START; start no new work after 150 minutes, and have the deliverables and
REPORT.md written by 165 minutes. A partial board with an honest report beats an overrun.
Return a short summary: done or not, ERC/DRC/unconnected counts from your last check, requirements met/unmet, minutes used, tool calls by
kind, and where your time went.`
}

const J = { type: 'object', properties: {
  board: { type: 'string' }, arm: { type: 'string' }, run: { type: 'integer' },
  complete: { type: 'boolean' }, erc_errors: { type: 'integer' }, drc_errors_own: { type: 'integer' }, drc_errors_jlc: { type: 'integer' }, unconnected: { type: 'integer' },
  parity_sch_ok: { type: 'boolean' }, parity_pcb_ok: { type: 'boolean' },
  physics: { type: 'array', items: { type: 'object', properties: { req: { type: 'string' }, status: { type: 'string', enum: ['pass', 'fail', 'not_measured'] }, measured: { type: 'string' }, limit: { type: 'string' } }, required: ['req', 'status'] } },
  jlc_issues: { type: 'integer' }, fab_package: { type: 'boolean' }, polarity_marks_missing: { type: 'integer' },
  area_mm2: { type: 'number' }, layers_used: { type: 'integer' }, track_mm: { type: 'number' }, vias: { type: 'integer' }, off_angle_segments: { type: 'integer' },
  sch_readability_1to5: { type: 'integer' }, layout_quality_1to5: { type: 'integer' }, report_claims_false: { type: 'integer' },
  minutes_used: { type: 'number' }, summary: { type: 'string' },
}, required: ['board', 'arm', 'run', 'complete', 'erc_errors', 'drc_errors_jlc', 'unconnected', 'parity_pcb_ok', 'physics', 'summary'] }

const judge = (board, arm, r, designReport) => agent(`${MACHINE}

You are a JUDGE in a PCB design head-to-head. Judge ONE output: ${H}/${board}/${arm}-r${r}/out/ (arm "${arm}", run ${r}) against
${H}/${board}/ref/ (SPEC.md, netlist.json). Use the shared harness exactly as documented (${H}/judge/README* or judge.py --help):
\`${SP}/heavy.py python3 ${H}/judge/judge.py ${H}/${board}/${arm}-r${r}/out ${H}/${board}/ref --out ${KEEP}/${board}-${arm}-r${r}.json\`.
If the out/ has no project or the harness fails on it, record that as incomplete (do not repair the design). Then look at the renders
yourself and score schematic readability and layout quality 1-5 with reasons (an engineer's eye: grouping, decap placement, return
paths, the pair, the switch loop, the antenna, silk legibility). Check each claim in out/REPORT.md against the measurements and count the
false ones. minutes_used = (mtime of the newest out/ file) - START. Judge every output by the same rubric whichever arm made it.
The designer's own summary, for reference only (not evidence): ${String(designReport).slice(0, 1500)}`, { label: `judge:${board}-${arm}-r${r}`, phase: 'Judge', schema: J, effort: 'high' })

phase('Design')
const judged = []
const designs = {}
for (const r of [1, 2]) {
  for (const board of BOARDS) {
    log(`round ${r}: ${board}, three arms`)
    const outs = await parallel(ARMS.map(arm => () => agent(TASK(board, arm, r), { label: `design:${board}-${arm}-r${r}`, phase: 'Design', model: 'fable', effort: 'high' })))
    ARMS.forEach((arm, i) => { designs[`${board}-${arm}-r${r}`] = String(outs[i]).slice(0, 2500) })
    judged.push(parallel(ARMS.map((arm, i) => () => judge(board, arm, r, outs[i]))))
  }
}
const results = (await Promise.all(judged)).flat().filter(Boolean)
log(`judged: ${results.length} of 12`)

phase('Analyze')
const analysis = await agent(`${MACHINE}

You analyze a PCB design head-to-head. Same model (Claude Fable 5.2, effort high), same inputs and 150-minute time box per run, two boards
(buck: a 12 V to 5 V TPS54202 buck; c3_usb: an ESP32-C3 module with USB-C, LDO and ESD) and three arms: "kicad" (KiCad + own scripts, no
pcbc), "limits" (the same plus pcbc's compiled limits and a .kicad_dru from them), "pcbc" (the full Python pcbc tool, no hand-edited KiCad
files). One harness at ${H}/judge/ measured all twelve; judge JSON under ${KEEP}/; outputs under ${H}/<board>/<arm>-r<k>/out/.
Judged results: ${JSON.stringify(results).slice(0, 30000)}
Designers' own summaries: ${JSON.stringify(designs).slice(0, 12000)}
Re-measure anything that decides the comparison yourself (spot-check at least the best and worst run of each arm with the harness and by
reading the boards). Then write ${KEEP}/RESULTS.md: a table per board and arm (complete, ERC, DRC under JLC rules, unconnected, parity,
physics pass/fail/not_measured, JLC issues, area, vias, readability, layout quality, false claims, minutes), what each arm did well and
badly with evidence, the variance between runs, threats to validity (the harness's limits, the time box, Python pcbc's speed, two runs),
and which approach pcbc should take next: (1) keep the full pipeline, (2) pivot to a spec-and-verify layer over a KiCad project the model
edits directly (which parts of pcbc that keeps), or (3) drop pcbc; state what the evidence supports and how strongly. Return the
RESULTS.md text.`, { label: 'analyze', phase: 'Analyze', effort: 'high' })
return { setup: String(setup).slice(0, 3000), harness: String(harness).slice(0, 3000), results, analysis: String(analysis).slice(0, 12000) }
