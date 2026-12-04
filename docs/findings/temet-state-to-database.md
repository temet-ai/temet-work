---
session_id:
  - f27b6413-e333-47a6-89b6-e128393ae722
---

# Moving TemeT's saved state into temet-work's database

TemeT keeps its state in files under `$XDG_STATE_HOME/temet/` on each machine, a few more under
`$XDG_CACHE_HOME/temet/`, and four kinds of document in each machine's herdr-core. This page lists
every one of them, says where each should go so that every machine reads and writes one copy in
temet-work's database, and sets out the commands, tables and issues that get it there.

Read from temet-herdr at `4ee2dc0` and temet-work at `fa6c094c` (both 3 Dec 2026). The file
counts are from omit's state folder; the Mac's was not read. Paths without a repository name are
in temet-herdr's `src/`.

Words: an issue goes through its **workflow**; a **stage** is one entry in the workflow (`plan`,
`review`, `merge`); a **step** is one run of a stage, one session or command, as `steps.json`
records it.

## The riskiest finding: two drivers on one issue

`drive.lock` is a `flock` on a file in the machine's own state folder (`drive.rs:2513`, `driving`
at `drive.rs:646`). It keeps a second driver off the same repository on the same machine and
nothing more. A driver on omit and one on the Mac for the same repository both take their own
lock and both run; `drive.rs:125-132` says so ("A driver that is not the hub still drives").

Today this is mostly harmless because an issue's workflow runs by itself only on the machine
that holds its `plan.toml` or `auto.toml`: with neither file, `read_auto` answers false
(`plan.rs:43`). Each driver therefore works the issues whose files it has.

Once temet-herdr#199 reads workflows from the daemon, both drivers see the same workflow with
`runs` true, and both start its ready stages. Nothing stops them:

- step ids are the largest id in the machine's own `steps.json` plus one (`steps::start`,
  `steps.rs:371`, under `steps.lock`), so both machines number their steps 1, 2, 3 for the same
  issue;
- the guard against starting a stage twice within a minute (`ONCE_MS`, `steps.rs:346`, checked at
  `steps.rs:422`) looks at local steps only;
- the check before a start (`notes::before_start`, `start.rs:1843-1853`) sees another machine's
  step only after it has written a result note, which is too late for a stage that is running.

The result is two sessions on one stage of one issue, two pushes to the same branch, and two step
records with the same id. Issues 3 and 4 below close this. They should be live on both
machines no later than #199 is.

## Inventory

Classes:

- **(a)** state that belongs in the database;
- **(b)** a copy of what the daemon already serves: read the daemon and the file goes;
- **(c)** a lock: a lease in the database, or nothing when the daemon's own ordering of commands
  does the job;
- **(d)** truly local to one machine, with the reason.

### The repository folder, `github/OWNER/REPO/`

| File | Holds | Written by | Read by | Class |
|---|---|---|---|---|
| `drive.json` | The driver's status: `pid`, `started_ms`, `beat_ms`, `now`, `held`, `note`, `sync_error`, `github_hold`, `idle`, `usage`, `hub`, `waits`, `settling` | `drive::write_status` `drive.rs:619`; removed on exit `drive.rs:2534` | tab `main.js:6977`; `runs::hub_of` `runs.rs:1683` | a |
| `drive.lock` | One driver per repository per machine | `drive::drive` `drive.rs:2513` (`try_lock`; `lock_within` 2500 after a restart) | `drive::driving` `drive.rs:646` | c |
| `sync.lock` | One sync at a time | `sync_as` `main.rs:1778`, `sync_lock` 2276, `relink` 2324 | same | c |
| `relink.lock` | A sync and the driver never add the same link line twice | `relink_open` `main.rs:2304` | same | c |
| `snapshot.json` | The last sync's view of GitHub, to diff the next one against | `finish_sync` `main.rs:1966`, `save_snapshot` 2293 | `finish_sync` | a |
| `events.jsonl`, `events.jsonl.1` | TemeT's event log: `{id, kind, at_ms, source, data}`, from GitHub (push, merged, opened, closed, labelled, failed, passed) and herdr (finished, lost, removed), stable ids | `events::append` `events.rs:30` from `finish_sync`, `drive` herdr source `drive.rs:2150`, `runs.rs:2080`, `report.rs:757`, `tidy.rs:330`, `slots.rs:259` | `events::read_last` `events.rs:57`; `runs.rs:1383`, `1981` | a |
| `events.lock` | Keeps two processes' rotations apart | `events::append_to` `events.rs:44` | same | c |
| `order.json` | `{milestones, issues}`: the order a person put them in | tab `saveOrder` `main.js:1954`, `writeState` 1965 | `state::load` `state.rs:41`; `relink_open` `main.rs:2311`; tab `loadOrder` 1938 | a |
| `list.json` | `{folded, hidden}`: what the list shows | tab `saveList` `main.js:1919` | tab `loadList` 1906 | a |
| `run.json` | Milestone runs: `{milestones: {N: {since, put, paused}}, at: {N: {run, pause, stop}}, shepherd: {on, at}}` | `milestones::update` `milestones.rs:80`, `write` 97 | `state::load` `state.rs:46`; `milestones::apply_due` 179; tab `loadRun` 1992 | a |
| `run.lock` | Keeps two changes to `run.json` apart | `milestones::lock` `milestones.rs:70` | same | c |
| `queue.json` | The schedules' queue: `last_due`, `next_id`, `seen_ms`, `starts`, `waiting` | `runs::SaveQueue` `runs.rs:1414` | `runs::boot` 1362, `describe` 1496 | a |
| `filed.json` | Per issue, the labels TemeT gave and how many tries | `filed::write` `filed.rs:53`, `label_new` 96 | `filed::read` 49, `is_seen` 85 | a |
| `filed.lock` | One filing pass at a time; stale after 120 s | `filed::Held` `filed.rs:66` | same | c |
| `summarize.lock` | One summary pass at a time | `summarize::run_with` `summarize.rs:325` (`Held`) | same | c |
| `links.json` | Each link line TemeT added (`"78 depends on 80": {line, at_ms}`), so a deleted line stays deleted | `links::link` `links.rs:348` | `links::link` 284 | a |
| `warm.json` | A warm session per kind: `session`, `folder`, `commit`, flags | `warm::change` `warm.rs:153` | `warm::choose` 292, `load` 539; `start.rs:1947`; tab `loadWarm` | a |
| `warm.lock` | Keeps two changes to `warm.json` apart | `warm::change` (`steps::Lock`) | same | c |
| `notices.json` | Notices a schedule's report raised for a person | `report::add_notice` `report.rs:623`, write 636 | tab `loadNotices` `main.js:6961` | a |
| `shepherd.json` | The shepherd: `adopted`, `asks`, `round`, `rounds`, `running`, `runs_on`, `session`, `terminal`, `fingerprint`, times | `shepherd::write` `shepherd.rs:774`, 783 | `shepherd::load` 744, 1507; tab `main.js:6986` | a |
| `shepherd/survey.json` | The survey a shepherd turn works from | `shepherd.rs:1330`, 1334 | same | a |
| `shepherd/R-STAGE.in.md` | A shepherd turn's input | `shepherd::advance` `shepherd.rs:1218`, 1270, `turn_input` 1309 | the turn's session | a |
| `shepherd/R-STAGE.md` | A shepherd turn's result | the turn's session | `shepherd.rs` fold | a |
| `shepherd/actions.jsonl` | The shepherd's actions and turn notes, appended | `shepherd::act` `shepherd.rs:1496-1502`; `notes::record_shepherd` | `shepherd::fold` 807 | a |
| `shepherd/adopt-pending.patch`, `adopt-N.patch` | The change a shepherd turn adopts | `adopt_change` `shepherd.rs:597`, 628, 661 | same | a |
| `merged/pull-P.json` (305 files) | Each merged pull request: title, labels, files changed, the paths of its plan and last results | `history::record_merges` `history.rs:269`, `relabel` 412, `rename_label` 424 | `history::records` 303, `files_of_area` 349 | a |
| `code/COMMIT.json` (6 MB for temet-work) | An index of the code at one commit | `code::index` `code.rs:251`, `prune` 268 | `code.rs`, `newest_step_folder` 109 | d |
| `schedules/NAME/runs/ID.json` | A schedule run's record | `runs::record` `runs.rs:178` | `runs.rs`, tab | a |
| `…/ID.notes.json` | A schedule session run's notes | `runs::add_notes` `runs.rs:119` | `report.rs` | a |
| `…/notes.lock` | Keeps two note writes apart | `runs.rs:109` | same | c |
| `…/ID.log` | A command run's output | `runs.rs:881-889` | tab, `report.rs` | a |
| `…/ID.exit.json` | `{exit, timed_out}` | `runs.rs:1065`, 1146 | `runs.rs` | a |
| `…/ID.context.md`, `ID.changes.md` | What a run was given and what changed since the last run | `runs.rs:1030`, 680-684 | the run's session | a |
| `…/ID.md` | A run's report | `report::write_md` `report.rs:716-725` | tab | a |

### An issue's folder, `issues/N/`

| File | Holds | Written by | Read by | Class |
|---|---|---|---|---|
| `steps.json` (149 files) | Every step: `id`, `name`, `role`, `program`, `model`, `effort`, `agent`, `session`, `folder`, `base`, `started_ms`, `result`, `tools`, `gathered`, `functions`, `transcript`, `warm`, `notes`, … | `steps::write_steps` `steps.rs:81` from `start` 371, `start_session` 397, `done` 123, `mark` 502, `change` 215, `add_note` 181, `mark_note` 201, `mark_stale` 685, `list` 714 | `read_steps` 73, `of` 490; `state.rs`; tab `watchSteps` 1859 | a |
| `steps.lock` | Keeps two changes to `steps.json` apart; stale after 10 s | `steps::Lock` `steps.rs:310` | same | c |
| `notes` inside a step; steps another machine made (`remote: {machine, step, session}`) | Copies of notes already in temet-work, with an unsent marker; other machines' steps rebuilt from their notes | `add_note`, `mark_note`; `notes::import` `notes.rs:359` | `state.rs`, `start.rs:1843` | b |
| `ID-NAME.md` (1,101 files) | A step's result text: a command step's output, and session results from before notes | `run.rs:51`; `start.rs:2624-2637` | `steps::result_note`, later stages, `history.rs` | a |
| `ID-NAME.context.md` (632), `ID-NAME.since.md` (22) | The context gathered for a session, and what the default branch did since its warm session's commit | `start::keep_gathered` `start.rs:2546-2559` | Claude Code, as `--append-system-prompt-file` (`start.rs:1570`) | a |
| `ID-NAME.settings.json`, `ID-NAME.mcp.json` (67 each) | One session's settings and MCP servers, with this machine's paths | `tools::keep` `tools.rs:565-573` | Claude Code, as `--settings` and `--mcp-config` | d |
| `plan.toml` (111), `auto.toml` (35) | The issue's own workflow and whether it runs by itself | `plan::put` `plan.rs:251`, `clear` 277, `set_auto` 294, `hand_set` 119 | `plan::read` 130, `auto_on` 64 | a (temet-work#347, temet-herdr#199) |
| `moves.json` (6) | Each move through the workflow: `{at_ms, from, to, skip, again, back}` | `steps::add_move` `steps.rs:697` | `steps::moves` 687 | a |
| `summary.json` (82) | The issue's summary, with the fingerprint it was made from; the module says each machine makes its own | `summarize::write` `summarize.rs:79` | `read` 69, `due` 135; tab | a |
| `check.lock` (91) | Held while a check step runs; a check step with no result whose lock nobody holds is lost | `check::hold` `check.rs:184` | `check::running` 198 | c |

### Elsewhere in the state folder

| Path | Holds | Written by | Class |
|---|---|---|---|
| `runs/OWNER/REPO/NAME/` | A schedule run another machine placed here: its changes file, gathered context and notes | `runs::placed_dir` `runs.rs:80`, `notes_dir` 87; copied back by `copy_remote_notes` 146 | a (the same records as the schedule runs above, written from the machine the run is placed on) |
| `ask-kit/HASH/` | A copy of ask-kit's config for one set of kits, with `keys.env` and links to the kits installed on this machine | `tools::write_kit_folder` `tools.rs:391-405` | d |

### The cache folder, `$XDG_CACHE_HOME/temet/`

| File | Holds | Class |
|---|---|---|
| `github/OWNER/REPO.json` | The repository's state; the daemon's `repo` answer is this file field for field (`docs/commands.md`, "Repositories for other clients") | b |
| `github/OWNER/REPO.http.json` | ETags for TemeT's own GitHub reads | b |
| `github/OWNER/REPO.daemon-sync` | When a sync last took the state from the daemon (`cache.rs:262`) | b |
| `github/OWNER/REPO.label-writes.json` | Recent label changes, so an older sync does not put old labels back (`cache.rs:284`) | b: the daemon's state already shows a write's result until GitHub's lists do |
| `github/hold.json` | TemeT's own wait after a GitHub rate limit (`github.rs:94`) | b |
| `sessions-v2.json` | Prompts read from this machine's Claude Code transcripts (`project.rs:97-131`) | d |

### herdr-core documents on each machine

These are not files, but they are TemeT state kept on one machine (`hub.rs:1-27`).

| Document | Holds | Class |
|---|---|---|
| `temet-hub.<h>` | The hub's lease: `{repo, machine, pid, started_ms, beat_ms}`, fresh under 3 minutes; other machines read it over `hc connect` | c |
| `temet-schedules.<h>` | What the driver knows of the schedules; tabs follow it | a |
| `temet-requests.<h>` | Requests to the hub: run a schedule, emit an event | a |
| `temet-slots` | The machine's session and command slots and who holds them, for every project (`slots.rs:1-25`) | a |

### Leftovers that are not TemeT's state

None of these is moved, and none is counted below.

- Files sessions wrote into issue folders: `shots/` screenshots (1.7 GB under temet-herdr's issues
  alone, 767 MB in #63), `README.md` in 10 of them, `2-implement-harness/`,
  `1-herdr-core-evidence/`. TemeT never reads them. A session wrote them beside its result file;
  once results are notes there is no folder in the state tree for a session to write beside.
- Temporary files (`*.tmp-PID`) and backups (`order.json.bak-20261202`, 9 `plan.toml.bak-*`).
- Folders that tests left in the real state folder: `github/o/*`, `owner/*`, `ankh-morpork/*`,
  `temet-demo/*`.
- `OWNER/REPO.moved-to-mac-2026-12-02/`, the copy omit kept of one repository's folder when that
  repository moved to the Mac on 2 Dec. The Mac's live folder is the one to move; this copy is
  read only to recover steps the Mac lacks.

### Count per class

Counted by row in the tables above (a row that names two files, such as `plan.toml` and
`auto.toml`, counts once).

| Class | Rows | Where |
|---|---|---|
| a | 34 | 24 in the repository folder, 6 in an issue's folder, placed runs, 3 herdr-core documents |
| b | 6 | step note copies and imported steps; five cache files |
| c | 12 | 11 lock files and the `temet-hub.<h>` lease |
| d | 4 | `code/COMMIT.json`, a session's settings and MCP files, `ask-kit/HASH/`, `sessions-v2.json` |

### Why each (d) stays local

- `code/COMMIT.json`: built from the code at one commit and the same on every machine that builds
  it. It describes git objects every machine already has, holds no decision or history, and is
  6 MB for one repository. Kept in the database it would be a second copy of the repository.
- `ID-NAME.settings.json` and `ID-NAME.mcp.json`: arguments to one Claude Code process, naming
  hook scripts, MCP server programs and the ask-kit folder by their paths on the machine that
  starts it. What the step used is already on the step (`tools`); these are made again at each
  start.
- `ask-kit/HASH/`: ask-kit's config for one session, with `keys.env` (API keys) and links into
  this machine's installed kits. Keys do not go in the database.
- `sessions-v2.json`: a memo of prompts read from this machine's Claude Code transcripts, which
  exist only where the session ran. The step records the session id and machine; another
  machine has no transcript to read.
- The text files Claude Code is given at launch (`--append-system-prompt-file`) are written to a
  temporary file from the database at each start and removed after it. That is a launch
  argument, so it is not counted as a kind.

## Where each (a) record goes

The design has five places in the database: `workflows` (temet-work#347), `steps`, `leases`,
`records` and `texts`, described in the next section. For each (a) kind:

| Kind | Record and key | Fields | Who writes | Two machines at once | Event a tab hears |
|---|---|---|---|---|---|
| `plan.toml`, `auto.toml` | `workflows`, by issue | as #347 | any tab, `temet` on any machine | `at_ms`, older loses (#347) | `WorkflowSet` |
| `steps.json` | `steps`, by (issue, step) | core reads `stage`, `kind`, `machine`, `started_ms`, `ended_ms`, `result`, `until`; the rest is TemeT's body | the machine running the step; any `temet` command that changes a step | the daemon gives the id; a change names the fields it sets, so two changes to different fields both stay; a start of a stage that has a live open step is refused | `StepStarted`, `StepChanged`, `StepEnded`, `StepLost` |
| `ID-NAME.md` | `notes`, kind `result`, with a `note_refs` row (`step`, `N:ID`) | as notes today | as notes today | note ids are made by TemeT and unique; the same id twice is kept once (`notes.rs` in temet-work) | `NoteWritten` |
| `ID-NAME.context.md`, `.since.md` | `texts`, key `step/N/ID/context` and `step/N/ID/since` | text | the machine starting the step | written once, by the starter | `TextKept` |
| `gathered` inside a step (148 KB in temet-herdr #148 step 10) | `texts`, key `step/N/ID/gathered` | text | the starter | written once | `TextKept` |
| `moves.json` | `records`, kind `move`, key `N/AT_MS` | `from`, `to`, `skip`, `again`, `back` | whoever moves the issue | each move is its own record | `RecordSet` |
| `summary.json` | `records`, kind `summary`, key `N` | as today | the holder of the `summarize` lease | one writer by lease; a fingerprint already says when it is stale | `RecordSet` |
| `drive.json` | `records`, kind `driver`, key machine name | as today, without `beat_ms` | that machine's driver, only when a field changes | one driver per machine (its `drive` lease); the beat is the lease's renewal | `RecordSet`; `LeaseLapsed` when it stops |
| `snapshot.json` | `texts`, key `snapshot` | the snapshot JSON | the holder of the `sync` lease | one writer by lease; events have stable ids, so a second sync's events are kept once | none needed |
| `events.jsonl` | `records`, kind `event`, key the event's stable id | `kind`, `at_ms`, `source`, `data` | sync, driver, schedules | the key is the stable id, so the same event twice is one record | `RecordSet` |
| `order.json` | `records`, kind `order`, key `milestones` and `issues/MILESTONE` | the ordered lists | any tab | `version`: a write sends the version it read and is refused if another landed first; the tab reads again and reapplies its move | `RecordSet` |
| `list.json` | `records`, kind `view`, keys `folded/ID`, `hidden/ID` | `true` | any tab | each fold or hide is its own record; unfolding removes it | `RecordSet`, `RecordRemoved` |
| `run.json` | `records`, kind `milestone_run`, key milestone; `shepherd_on` | `since`, `put`, `paused`, `run`, `pause`, `stop` | `temet milestone-run`, tabs, the driver applying what is due | `version`, as for `order` | `RecordSet` |
| `queue.json` | `records`, kind `schedule_queue`, key schedule name | `last_due`, `seen_ms`, `starts`, `waiting`, `next_id` | the hub (holder of the `hub` lease) | one writer by lease; run ids come from `next_id` under `version` | `RecordSet` |
| Schedule run `ID.json`, `ID.exit.json` | `records`, kind `schedule_run`, key `NAME/ID` | the record with `exit` and `timed_out` folded in | the machine running it | one run, one writer | `RecordSet` |
| `ID.notes.json` | `records`, kind `schedule_run_note`, key `NAME/ID/NOTE_ID` | as today | the run's session through `temet note` | each note its own record | `RecordSet` |
| `ID.log`, `ID.context.md`, `ID.changes.md`, `ID.md` | `texts`, key `run/NAME/ID/log` and so on | text; the log keeps its last 1 MB | the machine running it; the log is written when the run ends, and the running process writes its own output file until then | one writer | `TextKept` |
| placed runs `runs/OWNER/REPO/NAME/` | the same schedule run records and texts | | the machine the run was placed on | one writer | as above |
| `filed.json` | `records`, kind `filed`, key `N` | labels, tries | the holder of the `filed` lease | one writer by lease | `RecordSet` |
| `links.json` | `records`, kind `link`, key the link line | `line`, `at_ms` | the holder of the `relink` lease | one writer by lease | `RecordSet` |
| `warm.json` | `records`, kind `warm`, key `KIND@MACHINE` | `session`, `folder`, `commit`, flags | the machine whose session it is | a warm session can only be resumed on its own machine, so each machine writes its own keys | `RecordSet` |
| `notices.json` | `records`, kind `notice`, key notice id | as today | reports | each notice its own record | `RecordSet`, `RecordRemoved` on dismiss |
| `shepherd.json` | `records`, kind `shepherd`, key `state` | as today | the driver holding the `drive` lease on the machine in `runs_on` | `version` | `RecordSet` |
| `survey.json`, `R-STAGE.in.md`, `R-STAGE.md`, adopt patches | `texts`, keys `shepherd/survey`, `shepherd/R/STAGE/in`, `shepherd/R/STAGE/result`, `shepherd/adopt/N` | text | the shepherd's driver and turn session | one writer | `TextKept` |
| `actions.jsonl` | `records`, kind `shepherd_action`, key `AT_MS/SEQ` | as today | the shepherd's driver and turn session | each action its own record | `RecordSet` |
| `merged/pull-P.json` | `records`, kind `merged`, key `P` | as today, with plan and result as note ids in place of paths | the sync that sees the merge; `relabel`, `rename_label` | `version` for the relabel passes | `RecordSet` |
| `temet-schedules.<h>` | `records`, kind `schedules`, key `state` | as today | the hub | one writer by lease | `RecordSet` |
| `temet-requests.<h>` | `records`, kind `schedule_request`, key request id; the hub removes each when done | `kind`, `schedule`, `event`, `from`, `at_ms` | `temet schedule run`, `emit`, any machine | each request its own record | `RecordSet`, `RecordRemoved` |
| `temet-slots` | `records`, kind `slots`, key machine name; project `""` for machine-wide records | `{sessions, commands}` as today | each machine for its own key | `version`, as `doc.set` does today | `RecordSet` |

`temet-slots` is shared by every project on a machine, so its record sits under no project. The
`records` table allows an empty project for machine-wide kinds (`slots`, and nothing else for
now).

## Design: temet-work

Everything here follows #347: one command to set, one to read, one event per change, a table
written by the same commit as its event, and only a person or an outside client may write. Like
#347, a record belongs to an issue or project the daemon holds, as notes do today.

### Steps

The core needs to know a step for three things TemeT cannot do safely from two machines: giving
it an id, refusing a second start of the same stage while one is running, and marking a step lost
when the machine running it stops. So steps get their own table and core logic.

- `start_step`: the issue, the stage name, `kind` (`session` or `command`), the machine, TemeT's
  body (JSON the core keeps as it came and does not read), and `again` (true when a person asked
  to run the stage again). The daemon gives the step the issue's next id and answers it. It
  refuses, naming the step in the way, a start when a step of the same stage on the issue has no
  result and its `until` has not passed, and, unless `again`, a start of a stage whose last step
  started under 60 s ago. These are today's `once` rule and `check.lock` rule, held in one place.
- `change_step`: the issue, the step, and a map of top-level fields to set (`null` removes one).
  Fields it does not name stay as they are, so a driver marking a step stale and a `temet note`
  adding a result to the same step both stay.
- `end_step`: the issue, the step, the result (a note id, or `lost`, `stopped`, `failed` with
  why). After a step ends, `change_step` still sets body fields, because TemeT marks a step `acted`
  or `labelled` after its result.
- `renew_steps`: a machine and the steps it is still running, sent by its driver every minute.
  It sets each step's `until` three minutes on and makes no event.
- `steps`: one issue's steps, or every open step of a project.
- Events: `StepStarted`, `StepChanged`, `StepEnded`, `StepLost`. The daemon's own lease loop,
  which renews its claims every 10 s, ends a step whose `until` has passed as `lost`.
- Table `steps`, keyed by (issue, step), with `stage`, `machine`, `started_ms`, `ended_ms` and
  `until` as columns, the body as jsonb. A body over 64 KB is refused with its size; large text
  goes to `texts`.

### Leases

`claims` is the daemons' own table: its holder is a daemon, and only the daemon renews it. TemeT's
locks are held by a driver or a command on some machine, so they get a table of their own with the
same shape.

- `take_lease`: `kind` (`drive`, `sync`, `relink`, `summarize`, `filed`, `hub`), the project, a
  key (the machine name for `drive`, empty for the others), the holder (`machine`, `pid`) and how
  long (at most 5 minutes). Granted with an epoch when the lease is free, lapsed, or already the
  holder's; refused with the holder and its `until` otherwise.
- `renew_lease` with the epoch; `give_lease` with the epoch. A renewal with an old epoch is
  refused, so a holder that lost its lease finds out.
- `leases`: a project's leases.
- Events: `LeaseTaken`, `LeaseGiven`, `LeaseLapsed`. A renewal changes `until` and makes no event.
- Table `leases`: (kind, project, key) primary key, holder, epoch, until.

Most of today's locks need no lease, because the daemon applies commands one at a time and
`version` refuses a stale write: `steps.lock`, `run.lock`, `warm.lock`, `events.lock`,
`notes.lock` go. `check.lock` becomes the step's own `until`.

Which leases do what:

| Lease | Replaces | Held by | For |
|---|---|---|---|
| `drive`, key machine | `drive.lock` | each machine's driver | one driver per machine per project; `drive.json`'s beat |
| `hub` | `temet-hub.<h>` | the hub's driver | schedules run on one machine |
| `sync` | `sync.lock` | a sync on any machine | one snapshot writer |
| `relink` | `relink.lock` | a sync or the driver | links added once |
| `summarize` | `summarize.lock` and each machine making its own summary | one machine's driver | one summary per issue |
| `filed` | `filed.lock` | one machine's filing pass | labels given once |

Two drivers on two machines may still both run on one project, each starting its own sessions on
its own slots. The step start rule above is what keeps them off the same stage.

### Records and texts

Twenty small kinds above are TemeT's own: the core never decides anything from them. One
table for each would put TemeT's names into the core, which names no tool. So they share two
tables whose bodies the core keeps as they came, like `writes` and `facts` do for their kinds.

- `set_record`: project, `kind` and `key` (1 to 100 of `A-Za-z0-9._/@:-`), the body, and either
  `version` (the version read; refused if another write landed since, with the current version)
  or `at_ms` (older than the one on record: answered as kept, changing nothing, as in #347). With
  neither, the write replaces. Over 64 KB is refused with its size.
- `remove_record`: project, kind, key, and `version` or `at_ms` the same way.
- `records`: a project's records of one kind, optionally from a key prefix, newest first by
  position, at most 1,000 an answer with a cursor.
- `keep_text` and `text`: the same for text up to 16 MB (`TEXT_BYTES`; a text has no search
  index, so the notes' 1 MB does not apply), keyed by project and key. A text is written whole.
- Events `RecordSet`, `RecordRemoved`, `TextKept`, carrying project, kind, key and version. The
  body of a text is not in its event: a watcher that wants it asks with `text`.
- Tables `records` (project, kind, key, version, at_ms, body jsonb) and `texts` (project, key,
  text, at_ms). Event records (kind `event`) keep what rotation keeps today, about 20 MB a
  project, oldest removed first.
- `docs/privacy.md`: steps, records and texts hold what TemeT's sessions were given and wrote,
  their prompts' context, and logs of their commands; they are read by anyone who can reach the
  socket or `temet-work relay`.

## Design: TemeT

- `daemon.rs` gains a call for each command above, sent `as_client` like `note` and `write`.
- Each module that reads or writes a file in the tables above reads or writes through those calls
  when a daemon is set up, and keeps its file only on a machine with none, as #199 does for
  workflows. The `steps` module keeps its functions (`start`, `change`, `mark`, `done`,
  `add_move`) and changes what is under them.
- `notes::import`, the `remote` steps and the `notes` copies on each step go: every machine sees
  every step.
- The driver takes its `drive` lease at start in place of `drive.lock`, renews it every minute,
  sends `renew_steps` for the steps it runs, and takes `sync`, `relink`, `summarize`, `filed` and
  `hub` leases where it takes the locks today. `hub::read_lease` reads `leases`.
- A session start writes `context`, `since` and `gathered` to `texts`, and writes the text Claude
  Code is given to a temporary file for `--append-system-prompt-file`.
- The tab subscribes with `watch` and reloads on the events in the table above, in place of
  watching the folder and polling another machine's files (`machineOpts`, `REMOTE_POLL_MS`,
  `writeState` over `sh`).

## The one-time move

Each machine runs `temet move-state` once for every repository in its state folder. It sends what
it holds, in this order, and removes a file only after the daemon has answered that it kept it.

1. Workflows: as #199 decides (file mtime as `at_ms`, newer wins).
2. Steps, in two phases, so that both machines' steps are numbered together.
   - Phase one, on each machine in turn: `import_steps` sends one issue's steps with
     `was: {machine, step}` on each. A step whose `remote` names another machine is skipped,
     because the machine that ran it sends the real one. The daemon merges them with steps already
     imported for the issue, numbers them all again from 1 in order of `started_ms`, and refuses
     when the issue has a step that was started live rather than imported.
   - Phase two, on each machine once both have done phase one: TemeT reads `steps` and maps
     (machine, old id) to the new id from `was`.
3. Results. Each `ID-NAME.md` becomes a `result` note under the id TemeT would have made for it,
   with a `step` ref to the new id; a result already sent as a note (its id is on the step) is not
   sent again. Notes whose tag names (machine, old step) get a `step` ref through the map.
4. Gathered context, `since` and `gathered` go to `texts` under the new step id.
5. Repository records and texts, file by file. Where both machines have the same kind and key:
   `order`, `view`, `milestone_run`, `warm`, `slots` and `driver` keep the one with the later file
   time; `event`, `move`, `notice`, `link`, `merged`, `shepherd_action`, `schedule_run` and their
   notes are kept from both, since their keys do not collide or name the same thing;
   `summary` keeps the later fingerprint time; `filed` keeps the higher tries.
6. The copy left on omit of the repository that moved to the Mac (`REPO.moved-to-mac-2026-12-02`)
   is sent after the Mac's live folder, so only steps and records the Mac lacks are added.

TemeT's drivers are stopped on both machines for the whole move. Leftovers listed above are not
sent.

## Order of work

Each is one pull request. #347 and #199 come first, as asked; issues 3 and 4 must be live on
both machines before #199 is, because of the risk at the top.

### 1. temet-ai/temet-work#347: an issue's workflow in the daemon

As written.

### 2. temet-ai/temet-herdr#199: TemeT reads and writes workflows through the daemon

As written.

### 3. temet-work: steps in the daemon

Decided:
- `start_step`, `change_step`, `end_step`, `renew_steps` and `steps` as above; the daemon gives
  step ids, per issue, from 1.
- `import_steps`, for the one-time move: merges a machine's steps with those already imported
  for the issue and numbers them all in order of `started_ms`; refused when the issue has a step
  started live.
- A start of a stage that has an open step whose `until` has not passed is refused, naming that
  step; a start within 60 s of the stage's last start is refused unless `again`.
- The daemon's lease loop ends a step as `lost` three minutes after its last renewal.
- Table `steps`; a body over 64 KB is refused; events `StepStarted`, `StepChanged`, `StepEnded`,
  `StepLost`.
- `docs/privacy.md` and `docs/commands.md`.

Done when:
- Core: two starts of one stage on one issue from two machines give one step and one refusal;
  ids follow on per issue; a change to one field keeps the others; a step not renewed for three
  minutes ends as lost; an agent's start is refused. Each test fails without the change.
- Postgres: steps survive a restart and a project's open steps come in one query.
- Socket: a client watching hears a step another client started.

### 4. temet-herdr: steps through the daemon

Decided:
- `steps::start`, `start_session`, `change`, `mark`, `done`, `add_note`, `mark_note`,
  `mark_stale` and `add_move` use the daemon when one is set up; `steps.json` and `steps.lock`
  only on a machine with none.
- The driver renews its running steps every minute; a refused start is a wait, with the refusal's
  words in `waits`.
- `notes::import`, `remote` steps and each step's `notes` copy go.
- The tab follows steps through `watch`.

Done when: two drivers on two machines given one ready stage start one step between them (a test
with a fake daemon); a step's notes come from `notes`; no file is written under `issues/N/` for a
step on a machine with a daemon.

### 5. temet-work: client leases

Decided: `take_lease`, `renew_lease`, `give_lease`, `leases`; table `leases`; events
`LeaseTaken`, `LeaseGiven`, `LeaseLapsed`; renewals make no event; at most 5 minutes a lease.

Done when: core tests for take, refuse, lapse and take-over, and a stale epoch refused;
Postgres: a lease survives a restart; Socket: a watcher hears a lapse.

### 6. temet-herdr: drivers and passes take leases

Decided: `drive` (per machine), `hub`, `sync`, `relink`, `summarize`, `filed` leases replace
`drive.lock`, `temet-hub.<h>`, `sync.lock`, `relink.lock`, `summarize.lock`, `filed.lock`;
`drive.json` becomes the `driver` record, written on change.

Done when: a second driver on the same machine is refused with the first's pid; one summary and
one filing pass across two machines; the hub moves to the other machine three minutes after its
driver stops.

### 7. temet-work: client records and texts

Decided: `set_record`, `remove_record`, `records`, `keep_text`, `text`; `version` and `at_ms`
rules; 64 KB per record, 16 MB per text; tables `records` and `texts`; events `RecordSet`,
`RecordRemoved`, `TextKept`; event records keep about 20 MB a project.

Done when: core tests for a stale `version` refused, an older `at_ms` kept, an over-size record
refused, an agent refused; Postgres: a kind with a key prefix in one query; Socket: a watcher
hears a set.

### 8. temet-herdr: an issue's records through the daemon

Decided: step texts (`context`, `since`, `gathered`) in `texts`, written to a temporary file at
launch; result files as `result` notes; `moves.json` and `summary.json` as records.

Done when: a session started on one machine has its gathered context readable on the other; a
command step's result is a note.

### 9. temet-herdr: a repository's records through the daemon

Decided: `order`, `view`, `milestone_run`, `queue`, `filed`, `link`, `warm`, `notice`, `merged`,
`event`, `snapshot` as above; the tab reads and writes them through the daemon and stops writing
files on another machine over `sh`.

Done when: a move in the list on one machine shows on the other without a poll; two tabs moving
issues at once keep both moves; `events.jsonl` is not written on a machine with a daemon.

### 10. temet-herdr: schedules, runs and the shepherd through the daemon

Decided: schedule run records, notes, logs, context, changes and reports; placed runs write to the
same records from the machine they run on; `temet-schedules`, `temet-requests` and `temet-slots`
become records; the shepherd's state, survey, turns, actions and patches become records and
texts.

Done when: a run placed on the other machine needs no copy back (`copy_remote_notes` goes); a
schedule request made on one machine is done by the hub on the other.

### 11. temet-herdr: the one-time move

Decided: `temet move-state` as above, in two phases per machine, drivers stopped; files removed
only after the daemon kept them and phase two is done.

Done when: a test with two machines' folders whose step ids collide ends with one numbering in
`started_ms` order, every result note pointing at the right step, and no file left but the (d)
kinds and the leftovers.
