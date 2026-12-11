/** Derive flow-evidence.json: the steps of one stretch of TemeT's flow, read from the daemon's
 * PostgreSQL events table (flow-evidence.sql). Read-only. Rerun with `npm run evidence:flow`.
 * Needs the container `temet-work-pg` on this machine.
 */
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { MACHINE_LABELS } from './flow-labels.mjs';
const dir = path.dirname(fileURLToPath(import.meta.url));
const SEARCH_START = '2026-12-08T14:00:00+02:00';
const SEARCH_END = '2026-12-08T20:00:00+02:00';
const CUT_GAP_MS = 10 * 60 * 1000;
const w0 = Date.parse(SEARCH_START), w1 = Date.parse(SEARCH_END);
const sql = fs.readFileSync(path.join(dir, 'flow-evidence.sql'), 'utf8');
const out = execFileSync('docker', ['exec', '-i', 'temet-work-pg', 'psql', '-U', 'temet_work', '-d', 'temet_work', '-At', '-v', `w0=${w0}`, '-v', `w1=${w1}`], { input: sql, encoding: 'utf8', maxBuffer: 1 << 26 });
const raw = JSON.parse(out);

const columnOf = (stage) => {
  if (stage.startsWith('plan-review')) return 'plan-review';
  if (stage.startsWith('plan')) return 'plan';
  if (stage.startsWith('implement')) return 'implement';
  if (stage.startsWith('review') || stage.startsWith('frontend-review')) return 'review';
  if (stage.startsWith('merge') || stage === 'install') return 'merge';
  return null;
};
const roleOf = (stage) => {
  const [head, seat] = stage.split('/');
  if (seat === 'check' || head === 'install') return seat === 'check' ? 'check' : 'install';
  if (seat === 'arbiter') return 'arbiter';
  if (head.startsWith('plan-review')) return seat === 'reviewer-2' ? 'reviewer 2' : 'reviewer 1';
  if (head.startsWith('plan')) return 'planner';
  if (head.startsWith('implement')) return 'implementer';
  if (head.startsWith('review')) return seat === 'reviewer-2' ? 'code reviewer 2' : 'code reviewer';
  return seat || head;
};
const id = (s) => `${s.project}#${s.key}`;

const steps = raw.steps.map((s) => ({
  issue: id(s), step: s.step, stage: s.stage, column: columnOf(s.stage), kind: s.kind,
  role: roleOf(s.stage),
  program: s.program, machine: MACHINE_LABELS(s.machine), started_ms: s.started_ms, ended_ms: s.ended_ms,
})).filter((s) => s.column);

const START_MS = Math.min(...steps.map((s) => s.started_ms));
const END_MS = Math.max(...steps.map((s) => s.ended_ms));
const sorted = [...steps].sort((a, b) => a.started_ms - b.started_ms);
const cuts = [];
let busyUntil = sorted[0].ended_ms;
for (const s of sorted) {
  if (s.started_ms - busyUntil > CUT_GAP_MS) cuts.push({ from_ms: busyUntil, to_ms: s.started_ms });
  busyUntil = Math.max(busyUntil, s.ended_ms);
}
const iso = (ms) => new Date(ms + 2 * 3600 * 1000).toISOString().replace('Z', '+02:00');

const issues = {};
for (const s of steps) {
  const i = issues[s.issue] ||= { title: raw.titles[s.issue], first_ms: s.started_ms, merge_ms: null, done_ms: null };
  i.first_ms = Math.min(i.first_ms, s.started_ms);
  if (s.column === 'merge' && (i.merge_ms === null || s.started_ms < i.merge_ms)) i.merge_ms = s.started_ms;
  if (s.stage === 'install') i.done_ms = Math.max(i.done_ms ?? 0, s.ended_ms);
}
for (const m of raw.merged) {
  const i = issues[`${m.project}#${m.key}`];
  if (i) { i.merged_ms = m.at_ms; i.merge_ms ??= m.at_ms; i.done_ms = Math.max(i.done_ms ?? 0, m.at_ms); }
}

const evidence = {
  project: 'TemeT flow',
  projects: ['temet-work', 'mike'],
  date: '2026-12-08',
  timezone: 'SAST (UTC+2)',
  start: iso(START_MS), end: iso(END_MS), start_ms: START_MS, end_ms: END_MS,
  cuts,
  source: "the daemon's PostgreSQL database (schema temet_work, table events), StepEnded events, read by flow-evidence.sql; stage columns and roles derived by flow-evidence.mjs",
  rules: {
    columns: 'the stage name up to its first slash decides the column: plan, plan-review, implement, review, and merge (merge/check and install)',
    done: 'an issue is done when its last install step has ended or its pull request is merged',
    left_out: 'steps whose result is lost, issues of private repositories, issues whose install ended before the stretch began',
    cuts: 'a gap longer than ten minutes in which no step runs is cut out of the clip',
    machines: 'Mac for a macbook host, Linux for omit (flow-labels.mjs)',
  },
  issues,
  steps,
};
fs.writeFileSync(path.join(dir, 'flow-evidence.json'), JSON.stringify(evidence, null, 1) + '\n');
const merged = Object.entries(issues).filter(([, v]) => v.merge_ms).map(([k]) => k);
console.log(`window ${iso(START_MS)} to ${iso(END_MS)}, cuts ${cuts.map((c) => iso(c.from_ms).slice(11, 16) + '-' + iso(c.to_ms).slice(11, 16)).join(', ')}`);
console.log(`flow-evidence.json: ${Object.keys(issues).length} issues, ${steps.length} steps (${steps.filter((s) => s.kind === 'session').length} sessions), ${merged.length} reached merge: ${merged.join(', ')}`);
