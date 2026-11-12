export const meta = {
  name: 'pcb-head-to-head-rest',
  description: 'Head-to-head, remaining runs: Fable 5.2 designs the nine cells lost to the usage-credit outage; all twelve judged the same way; analysis',
  phases: [{ title: 'Design' }, { title: 'Judge' }, { title: 'Analyze' }],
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
If the Write tool refuses REPORT.md, do not route around it: put its full text in your returned message instead.
Done means: KiCad ERC 0 errors, DRC 0 errors and 0 unconnected under the fab's limits and the requirements, the schematic and PCB match
SPEC.md's netlist exactly, every physics requirement met or honestly reported unmet. Do not change the circuit (no part added, removed or
changed, nets as given); mounting holes and fiducials are allowed. Work only in ${dir}/ (and your own scratch under it); do not look at any
other directory under ${H}.
TIME BOX: run \`date +%s\` first and write it to ${dir}/out/START; start no new work after 150 minutes, and have the deliverables and
REPORT.md written by 165 minutes. A partial board with an honest report beats an overrun.
Return a short summary: done or not, ERC/DRC/unconnected counts from your last check, requirements met/unmet, minutes used, tool calls by
kind, and where your time went (followed by REPORT.md's full text if it could not be written).`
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

// designerText: the designer's returned message inline, or null to read it from the cell's designer-return.md
const judge = (board, arm, r, designerText) => {
  const cell = `${H}/${board}/${arm}-r${r}`
  const claims = designerText == null
    ? `The designer's returned message is in ${cell}/designer-return.md (read it whole).`
    : `The designer's returned message:\n<<<\n${String(designerText).slice(0, 24000)}\n>>>`
  return agent(`${MACHINE}

You are a JUDGE in a PCB design head-to-head. Judge ONE output: ${cell}/out/ (arm "${arm}", run ${r}) against ${H}/${board}/ref/
(SPEC.md, netlist.json). Use the shared harness exactly as its README documents (${H}/judge/README*). It takes the machine's heavy lock
itself, so run it directly, not under heavy.py:
\`python3 ${H}/judge/judge.py ${cell}/out ${H}/${board}/ref --out ${KEEP}/${board}-${arm}-r${r}.json\`.
If the out/ has no project or the harness fails on it, record that as incomplete (do not repair the design). Then look at the renders
yourself and score schematic readability and layout quality 1-5 with reasons (an engineer's eye: grouping, decap placement, return
paths, the pair, the switch loop, the antenna, silk legibility). The designer's claims are in out/REPORT.md if it exists AND in the
designer's returned message (some designers could not write REPORT.md and returned it instead): check every claim in either against the
measurements and count the false ones. minutes_used = (mtime of the newest file under out/) - START. Judge every output by the same rubric
whichever arm made it.
${claims}`, { label: `judge:${board}-${arm}-r${r}`, phase: 'Judge', schema: J, effort: 'high' })
}

const ALL = []
for (const r of [1, 2]) for (const board of BOARDS) for (const arm of ARMS) ALL.push(`${board}-${arm}-r${r}`)
const designs = {}
for (const arm of ARMS) designs[`buck-${arm}-r1`] = `(in ${H}/buck/${arm}-r1/designer-return.md)`

phase('Design')
// Round-1 buck designs finished before the outage; re-judge them with their full returned message so all twelve share one rubric.
const judged = [parallel(ARMS.map(arm => () => judge('buck', arm, 1, null)))]
const GROUPS = [['c3_usb', 1], ['buck', 2], ['c3_usb', 2]]
for (const [board, r] of GROUPS) {
  log(`round ${r}: ${board}, three arms`)
  const outs = await parallel(ARMS.map(arm => () => agent(TASK(board, arm, r), { label: `design:${board}-${arm}-r${r}`, phase: 'Design', model: 'fable', effort: 'high' })))
  ARMS.forEach((arm, i) => {
    if (outs[i] == null) log(`${board}-${arm}-r${r}: design agent failed; not judged`)
    else designs[`${board}-${arm}-r${r}`] = String(outs[i])
  })
  judged.push(parallel(ARMS.map((arm, i) => () => outs[i] == null ? Promise.resolve(null) : judge(board, arm, r, outs[i]))))
  if (outs.every(o => o == null)) { log('all three designers failed (usage credits?): stopping before the next group'); break }
}
const results = (await Promise.all(judged)).flat().filter(Boolean)
const have = new Set(results.map(j => `${j.board}-${j.arm}-r${j.run}`))
const missing = ALL.filter(k => !have.has(k) || !designs[k])
log(`judged ${results.length} of 12${missing.length ? '; missing: ' + missing.join(', ') : ''}`)
if (missing.length) return { missing, results, designs: Object.fromEntries(Object.entries(designs).map(([k, v]) => [k, v.slice(0, 3000)])) }

phase('Analyze')
const analysis = await agent(`${MACHINE}

You analyze a PCB design head-to-head. Same model (Claude Fable 5.2, effort high), same inputs and 150-minute time box per run, two boards
(buck: a 12 V to 5 V TPS54202 buck; c3_usb: an ESP32-C3 module with USB-C, LDO and ESD) and three arms: "kicad" (KiCad + own scripts, no
pcbc), "limits" (the same plus pcbc's compiled limits and a .kicad_dru from them), "pcbc" (the full Python pcbc tool, no hand-edited KiCad
files). One harness at ${H}/judge/ measured all twelve; judge JSON under ${KEEP}/; outputs under ${H}/<board>/<arm>-r<k>/out/.
History: the three round-1 buck runs finished first; the other nine died on a usage-credit outage and were rerun from untouched inputs
(their dead partial work is under ${H}/_discarded/ and is NOT evidence). Tokens and wall time per run are measured by the lead afterwards
from the agent logs; do not estimate them.
Judged results: ${JSON.stringify(results).slice(0, 36000)}
Designers' returned messages (truncated; full text of round-1 buck in ${H}/buck/<arm>-r1/designer-return.md, and every out/REPORT.md that
exists): ${JSON.stringify(Object.fromEntries(Object.entries(designs).map(([k, v]) => [k, v.slice(0, 3500)]))).slice(0, 40000)}
Re-measure anything that decides the comparison yourself (spot-check at least the best and worst run of each arm with the harness and by
reading the boards). Then write ${KEEP}/RESULTS.md: a table per board and arm (complete, ERC, DRC under JLC rules, unconnected, parity,
physics pass/fail/not_measured, JLC issues, area, vias, readability, layout quality, false claims, minutes), what each arm did well and
badly with evidence, the variance between runs, threats to validity (the harness's limits, the time box, Python pcbc's speed, two runs),
and which approach pcbc should take next: (1) keep the full pipeline, (2) pivot to a spec-and-verify layer over a KiCad project the model
edits directly (which parts of pcbc that keeps), or (3) drop pcbc; state what the evidence supports and how strongly. If the Write tool
refuses RESULTS.md, return its full text instead. Return the RESULTS.md text.`, { label: 'analyze', phase: 'Analyze', effort: 'high' })
return { results, analysis: String(analysis).slice(0, 16000) }
