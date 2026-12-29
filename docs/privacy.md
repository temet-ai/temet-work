# What temet-work stores and sends

<!-- Reference, not reassurance: one plain sentence per fact, no stacked "never"/"only". -->

When a person creates an issue or milestone, the daemon sends the text to the
tracker on their behalf. An issue includes its title, body, milestone and supported
labels. GitHub receives a milestone’s title, description and optional due date in
`POST milestones`. The daemon uses `GET milestones?state=all` to resolve a name or
find a creation after a lost reply. It reads a newly made issue with `GET issues/N`
when the project has yet to see it.

The event log keeps the mirror request and its result. A filing event records any
labels the tracker omitted. The view and project summary include the tracker id,
milestone availability and the titles, milestone names, ids, status, result numbers
or failure reasons of pending creations and those finished in the last hour. The
window keeps unsent issue drafts in memory by project until it closes. It also keeps in
memory which of the daemon's problems a person cleared, until the daemon starts again, and
sends that nowhere. The reason typed to overturn a decision stays in memory until it is sent or
cancelled, or the window closes. The window clears it when another run of the daemon answers, or when the connection
to a daemon too old to name its run comes back. It then says how many it cleared, without their
text, and sends none of them to the new run.

A refiner's `file --part-of` records the parent issue id in the filing event and the piece's
id on the parent in the database. It sends the piece's title, body, milestone and dependency
links to the project's tracker. When all pieces are done, the daemon posts a comment on the
parent naming the pieces and closes it in the tracker. When a person closes and reopens
the parent, the daemon clears its list of pieces along with its plan.

`temet-work add --create OWNER/NAME`, and Enroll in a client that sends the same, sends the
folder's files that git does not ignore, and its history when it has one, to a new GitHub
repository, private unless the person chose public. Nothing is sent without that flag or press, or
when a file is named like a secret.

The daemon keeps which projects' automatic work a person paused, each with the time, in the
database's `facts` table under the kind `project_pause`, until the project is started again. The
pause and the start are events that name the project and nothing else.

The daemon keeps how a person ran each milestone, in the database's `facts` table under the kind
`milestone_run`: the project or area and milestone name, its state, when the state began, the
stage a run goes up to and the times set for run, resume, pause and stop.
The fact and the events that set or fire a run keep the exact name in `until_stage`
or the loop word in `until`. The scheduled name is in `pending.run.until_stage`
beside `at_ms`. Every daemon reading the events and clients reading the milestone
run through status, the view or a watch receive these names. It also reads the
issue numbers of each client record of kind `order` and key `issues/…` into memory when the
record is set or loaded, to start a milestone's issues in the order a person kept; they are not
kept anywhere else. The view, `status --json` and the window's watch carry the run of each
milestone.

The CLI, MCP and desktop send the issue, stage name and version guard (`expect` or
`force`) for a move. The daemon sends the issue’s ordered `moves` with any `flow:`
prefix, the corresponding `move_lanes`, `loop_word`, skipped stage names and round
numbers in `skipped`, and the current stage, rounds and waits. A move reply names the
destination and any detached pull request numbers and repositories.

The issue stream’s `StageMoved` event records the issue, destination name and loop
phase, round, skipped names and rounds, stages reset, and displaced agent IDs with
their execution numbers when known. The issue object keeps the last move’s event
position, destination and round, skipped rounds, displaced assignment cutoffs and
stage visit counts. A displaced step ends as stopped. Existing `Moved` events keep
their loop phase. Milestone runs also record the resolved loop state.

`MergeIssued` and `MergeSettled` record the issue, merge execution, attempt serial,
repository, pull request number and head commit. The issue object keeps the outstanding
attempt under `selection.issued` until the result is known. While it is outstanding the
view offers no moves. A recovering daemon checks the pull request before proceeding.

A plan with `change: none` keeps its `finding` in the plan row and the `PlanWritten` event,
with recognized credentials replaced. The briefs of the plan's reviewers and arbiter and of
a later refiner carry the finding to their model providers, and `temet-work issue` prints
it. Once it is approved, the daemon posts that text on the issue as one comment in the
project's tracker, where everyone who can read the issue can read it, and closes the
issue. `FindingProgress` and `FindingClosed` record the issue, the plan's revision, the
merge execution, whether the comment is due, sent, posted or unsure, the tracker's last
error and when the next write may go. The issue object keeps the same under
`selection.closing`, also after the issue closes.

The stored issue keeps completed stage names and each concurrent review's execution,
seats, verdicts and result note reference. When a rewind or move follows a client
step, the issue also keeps the step number and target stage name to count rounds.
The view sends each stage's column number
and direct predecessor names on the project and issue rows. It also sends the
ordered stage names, kinds and colors from the flow file and each
open issue's status and board column. Its stage rows include round, look, state, the
source of a send-back and the active agent's id, runtime and model when known. On
`watch_summary` the rows are sent with the followed issue's detail. Run groups
include the flow stage name the daemon recorded on the steps.

Account outage detection keeps a health record in the database's `facts` table: the runtime,
machine and declared account name, a consecutive failure count capped at three, up to two
issue ids from that streak, the last failed turn's error line, the next recovery time and
the admitted recovery attempt and its agent id. `AccountProbe` events record the account,
recovery time and admitted issue and role or investigator group. The existing agent events
supply the turn results. A successful turn removes the health record. Problems includes the
failing account and its last error line in `status` and the view sent to clients.

Launch safety keeps `launches` facts by issue or group and role: agent id, timestamp,
machine, runtime and configured account name, and whether the launch is pending or
settled. `LaunchPending` and `LaunchSettled` events carry the agent id. A new attempt
removes settled entries older than 15 minutes from that work's fact; pending entries and
the events remain. The daemon uses these facts for admission and shows unresolved starts
under Problems.

Quota waits are `quota` facts keyed by runtime and configured account name across machines.
They contain the failed recovery count, next recovery time, last error line, selected
probe, agent id, whether its recovery turn was sent and whether only a usage limit
lengthens the next wait. `QuotaProbe` records the account, retry time, admitted session
or work and that same choice. `QuotaTurnRan` records the agent whose recovery
turn was read as still working. A successful recovery removes the fact. Existing
limited sessions seed these facts during migration. Problems sends the account, error,
retry time and recovery agent to clients during a cooldown. While the outcome of a
sent recovery turn is unknown, Problems identifies the account, agent and machine.

For an existing PostgreSQL store, verification uses the last transaction number
before launch accounting began. The migration keeps that number in the
`launch_safety` record of `kept store`, or a null value if it cannot establish
the boundary. The record stays in the database and contains no session text.

The daemon records a request to read a tracker with its project id. A request can
bring the next sync forward. The view includes the last successful read time, any
current failure and when it began, whether a read is running and when a rate limit
lifts. A window follows these details for the selected project.

The database stores machine ids, session and command limits, accepted project ids
and disk floors in `MachineSet`. Slot requests, grants and releases record the owning
issue, project or global stream, machine, kind of work, job description and ticket.
The view sends machine names, with which one is the daemon's own (`own_machine`), limits, accepted projects and the holders of both pools,
disk limits, which one holds the machine, the issues waiting for it, free bytes and the time of the last disk reading. The window shows
a machine as reached for three minutes after that answer. Account entries include
the runtime, machine, configured account name, failure line and retry time, and
how many agents are waiting on a limit with their next recovery time. The daemon
keeps the tracker and disk readings in memory.

## Credential markers in agent text

Before the daemon logs an agent's words, it replaces recognized GitHub tokens,
Anthropic and OpenAI keys, AWS access key ids, Slack tokens and PEM private
keys with markers such as `[redacted:github]`. This covers notes, activity
lines, block and error messages, review points from each seat, replies, messages,
questions, decisions and plan checks. Views and comments built from these
events carry the same markers. Replaying old events masks those fields in
memory and leaves the original log on disk.

The check matches text patterns. It can miss a secret in another format or
one split over several events. It leaves commands and repository contents
alone. Keep credentials out of messages and notes.

## Unheld work in Problems

Each daemon keeps the host, repository, number and source branch of open
author pulls it has observed, and the project, machine, folder ID and path of
dirty author worktrees. On an author start it records the issue, project,
host, repository and assigned branch in memory. When an author replaces a
pull, the daemon remembers the old host, repository and number across a
close so it can match a late answer or a reopen. It uses existing pull reads,
accepted same-repository pull deliveries and the runner's preparation and removal scripts. Git checks
the working tree locally. The new script output reports clean or dirty for
the target and old pool folder, without file names or contents.

The listing is local to the daemon until restart, project removal or a later
observation that clears it. A holder hides the entry. It adds no database
record or network request. Leaving a dirty worktree uses the existing
`WorktreeLeft` event with the folder ID. The files remain on that machine.

Clients reading Problems see repository, number and branch for pulls, and
machine and folder ID for worktrees. Text `status` also shows the path.
The JSON view, watch and health replies omit the path from these lines.
The public page counts problems without their text. These entries send no
webhook notices.

## Notices

The daemon keeps what waits on a person as notices: a start that failed, a stage held, a stage
file that does not read, a problem line, a scheduled run that failed or was missed. Each holds
an id, its kind, the project and issue it is about, its version, when it began, whether a
person dismissed it, the condition it stands for (a role, stage and reviewer seat, a wait, a
pull request number, a run number, or a problem's key) and one line of text. The text is cut
to 300 characters and goes through the credential markers above. It can name issue titles,
agents, machines, paths and a service's error. A work folder is named by its id. For a stage file it holds the kind and place of
the error, without the lines of the file a TOML error quotes and without what git printed.

The current notices are in the database's `facts` table under the kind `notices`, one row for
each issue, project, daemon and the global claim that had one, with the count its ids come
from. A notice leaves its row when the condition clears. The row and its count stay. Each
beginning, change of text, dismissal and end is a `NoticeChanged` event, which stays in the
event log with the times; nothing prunes it. Every daemon on the database loads the rows and
follows the events.

Clients of the daemon's socket get the notices: `temet-work notices`, and every `watch` and
`watch_summary` connection. The status page has none. `notify` addresses get the text of each
new one ("Where it sends data").

## Merged pulls

The daemon stores tracker label names with synced issues. Jira returns labels
in the existing issue search. Ready checks keep repository-relative file names
with the pull number and head commit. The daemon reads those paths from the
local Git copy, including deleted files and both names of a move.

The event log and database keep a snapshot per issue, repository and pull
from each confirming stream. It includes the issue key, title and labels,
changed paths, structured plan (including settings and bug test), final review
round, verdict, points and latest result note for that round, merge time and
commit when known. These snapshots remain after the issue closes. The daemon
redacts credentials in snapshot text and omits labels and paths that redaction
would change. If a path list is too large or cannot be read as UTF-8, the daemon
reports the omission in Problems.

`temet-work merged` returns the combined records over the daemon socket.
Analysts cannot see held-out issues. A stage brief can send the session runtime
the keys, titles and repository-qualified paths of up to ten earlier issues
in the same project sharing a label or a path in the same repository. The
brief budget drops older matches first.

PostgreSQL keeps merge snapshots in the `merge` rows of `temet_work.facts`.
Pending slot requests and grants carry the owning stream, machine, job name,
whether the job is a command, and the ticket number.

## Cleaning up finished work

The issue record keeps branch creation and merge evidence across restarts.
It includes project, repository, code host, issue, revision, machine, checkout
and worktree paths, a digest of the origin address and first local branch reflog entry, branch name, pull number
and source head. A terminal record holds the group, issue, agent, start time,
machine, runner, terminal address, herdr core ID, launch digest and whether the agent ended
and the daemon confirmed closure. The launch label contains the SHA-256 of
the agent secret. Tidy never stores the secret or the raw origin address.

An apply records the request number, scope and reserved targets before work
starts. It records completion and one result per machine, with item names,
process IDs, removals, skips, errors and identifiers to avoid repeating work.
The daemon keeps an interrupted reservation so a restart cannot repeat an
uncertain write. A preview returns its list only to the caller.

The runner sends the checkout and worktree paths, branch names, origin
digests and expected heads to the checkout machine. The code host receives
repository, pull and branch queries, including open requests that use the
branch as a source or destination. A conditional Git push names the
remote ref and expected source head. Git uses the daemon's own credentials.
At launch the daemon reads the local core ID from the connection. For a
remote launch it requests the terminal list filtered by launch digest to
identify the remote core. On each herdr machine a Python helper receives
terminal addresses, expected core IDs, labels, closure flags, socket
information and the preview flag. It reads the terminal list and compares
local process identities, start times and environment markers there. Only item indexes, process IDs and outcomes
come back. No process arguments, environments, raw listings or agent
secrets go into the reply, event log or stored cleanup state.

## Project documents and session history

`docs`, `sessions` and `show --on` send the person token to the daemon.
The CLI can read the token file. MCP takes the token from
`TEMET_WORK_PERSON_TOKEN` alone. The daemon checks the token and refuses
agents before starting these reads. The runner receives the machine and
folder paths needed for the read, plus the requested relative path for a
local file. The daemon does not pass the person's token in the helper arguments.

`docs` uses the shared bare copy and Git credentials described below. It sends
repository paths to the client. The machine helper checks Git's index and
ignore rules and examines local instruction files for size and text. It
returns the paths of eligible CLAUDE.md, CLAUDE.local.md and `.claude/rules/`
files. `show --on` sends the selected file's contents through the runner to
the daemon and the requesting client. These files may contain private text.

`sessions` reads local Git worktree metadata and scans Claude Code and Codex
history under the helper's runtime homes (`CLAUDE_CONFIG_DIR` or `~/.claude`,
`CODEX_HOME` or `~/.codex`). It reads recorded working folders to identify
matches, including sessions a person started. It can also read the local
Claude status-line cost file. The runner, daemon and client receive matched
session ids, runtime and machine names, absolute folders, first user prompts,
pull request links, available costs and last activity times. Prompt text may
contain secrets. The helper makes no runtime, tracker or pricing API request.

The daemon returns source errors and truncation notices to the caller. It
does not collect these lists in the background, log transcript text or save
the lists, prompts or local file contents in the database. A client can keep
what it receives.

## Where it sends data

Local agent programs receive an empty `TEMET_WORK_DAEMON` and the absolute pathname
of the daemon's listener in `TEMET_WORK_SOCKET`. These values override any address or
socket the terminal service inherited.

The Codex launch command selects three fields for the terminal title. The terminal and
subscribers to its title events can see the thread title, project name and run state.
The Herdr runner discards title events.

A stage file can supply an agent's runtime (`program`), model and effort. For
reviewers these can come from the reviewer's table, and the model can also come
from `reviewer_models`. The daemon passes the chosen values to the runtime and
keeps them in `AgentStarted`. The file stays in the project's `flow` setting.
Problems shows rejected values with the stage, role, group and runtime, and
names the reviewer for a rejected reviewer choice.

| To | What | When |
|---|---|---|
| GitHub's GraphQL API | The daemon sends the repository owner, name and issue number. It asks for up to 20 pull requests that would close the issue and 10 branches linked under Development. It stores the same-repository open pull request heads and linked branch names in the issue and the `IssueBranchesRead` event. A pull request read also records whether the head is in a fork. | Before preparing an issue worktree, once per issue while it holds its folders. A failed read is tried again after a minute. |
| GitHub's REST API, called by the daemon itself (`crates/services/github/src/rest.rs`, through `HTTPS_PROXY` when it is set) with the token in `GITHUB_TOKEN` or `GH_TOKEN`, at api.github.com or the `GH_HOST` server's `/api/v3` | Reads each issue's `author_association` to infer whether its author can write to the repository. It treats `OWNER`, `MEMBER` and `COLLABORATOR` as having write access. GitHub members and collaborators can have read-only roles. For any other or missing value, the daemon records `from_outside` on the issue and its sync event and leaves the issue new until a person runs `temet-work refine ID --send` or a later sync reports one of those three values. Reads issues, open milestones with their due dates, the issues each open issue is blocked by (`issues/N/dependencies/blocked_by`, for an issue whose summary counts any), and the state of an issue another depends on; reads one issue, open or closed, that history moved in names and the daemon never took in, and keeps it as it keeps a synced one; comments on and closes issues; creates each issue an investigator files or an analyst's code change is filed as, with its title, text (including any `Filed by session ID.` line required by the project and readable on the tracker) and its milestone's number; links an issue as blocked by another (`POST issues/N/dependencies/blocked_by` with the blocking issue's id, read first with `GET issues/M`), for each `--depends-on` of a filed issue and each issue a `temet-work depend` names; sets an issue's title for a person's refine, and once to put the issue's number in it where the project lists `issue_types`. Reads pull requests, whether each is a draft, each one's branch and head commit, and the check runs and statuses of that commit, and the workflow runs of a merge commit; merges pull requests by the `merge` setting (`squash` unless set otherwise); for `temet-work ci`, each failing Actions job's steps and its log, of which the daemon keeps the lines its failed steps wrote, in memory until it stops, the newest 64 up to 16 MB together; the check runs and statuses of the default branch's head (`commits/HEAD`), without logs, when a check fails on a pull request and every `ci_every` while an issue waits on a check failing there too; asks GitHub to re-run the failed jobs of the head's failed workflow runs of a pull request (`POST actions/runs/ID/rerun-failed-jobs`, after listing the runs by the head commit) once that check passes on the default branch; files one issue titled `Main is red: CHECK` (`fix: Main is red: CHECK` where the project lists `issue_types`), with the repository, the check and the issue that found it in its text, for a check failing on the default branch; and the check runs and statuses of the head of each pull request in review, without logs, to answer `temet-work ci`, in memory until a delivery names the pull request, a read finds another head or the issue leaves review. A read is sent with the ETag of the last answer to the same address, which the daemon keeps in memory with that answer until it stops, the 512 answers used most recently, one store for the tracker, the code host and the mirror, so an unchanged one comes back with no body; the check runs of a commit no open pull request or default branch is at any more are dropped from it when the mirror's read of the repository sees the head move | Issues and milestones at every sync, every 60 s by default (`sync_every`); a pull request every 30 s while it is in review (while a project's webhook channel is connected, both only when a delivery says something changed, once after each connect, and a pull request once when it enters review or a new round), with its check runs and statuses only until its CI has finished for the round, and a merge commit's runs every 30 s while the next repository waits for them (while the channel is connected and they run, only when a delivery says CI on the default branch changed); each connect leads to at most one sync each `sync_every` and one read of each pull request in review each `ci_every`; closes and merges when the loop calls for them; an issue when an investigator runs `temet-work file`, and a link for each of its `--depends-on`; a link for each issue a person, refiner or author names in `temet-work depend`; one issue when a person's or outside client's note or workflow set, or a move of steps, names it and the daemon does not have it; checks when someone runs `temet-work ci`, unless the daemon's own read holds them, and each failing job's log the first time; a title when a person runs `temet-work refine --title`, or saves a changed title in the window's Refine dialog. After an answer that refuses a request for a rate limit, the daemon sends nothing on the token, for this row or the next, until the time that answer gives (`Retry-After`, else `x-ratelimit-reset`, else a minute, at most an hour; a later such answer can only make it later); syncs, pull request reads and writes that fall due meanwhile fail without a request. The daemon keeps that time in memory only, so a restarted daemon, or a second daemon on the same token, sends one request before it is refused and holds too |
| GitHub's REST API for the compact issue list (`crates/services/github/src/mirror/rows.rs`) | The daemon syncing a project keeps its latest complete open issue and milestone listings in memory until replacement or restart. It keeps numbers, titles, states, update times, milestone numbers, label ids, names and colours, milestone due dates and counts, hashes for comparison and a local change number. The compact copy omits issue bodies and descriptions. The mirror keeps up to 256 recent issue creations, label assignments and moves per repository for the compact list. It applies them until sync catches up or they reach ten minutes old. A request for closed issues sends `GET /repos/OWNER/REPO/issues?state=closed&milestone=N&since=UTC&per_page=100`. The `since` value is the last whole second before the cutoff. GitHub filters by update time. The daemon returns issues closed at or after the cutoff, with their close times. It discards the raw pages after the read and never adds them to the REST cache. | Open reads use memory only. The existing sync schedule and API response store stay the same. The receiving daemon sends one list request per closed read, following up to 20 pages. For multiple pages it rechecks the first page and repeats the chain at most once if the ETag changed. An incomplete read returns an error. Idle lists send nothing. |
| GitHub's REST and GraphQL APIs, for an outside client's `repo`, `pull`, `pulls` and `write` (`crates/services/github/src/mirror.rs`), with the same client, token and store of answers | For `repo` and `pulls` (sharing one repository refresh): a repository's milestones, open issues with the issues each is blocked by (for one whose summary counts any), labels, pull requests, branches, the issues closed since the start of the day a week ago, the repository itself, every open pull request on its own (of which the state keeps its additions, deletions, changed files, commits, comment counts and mergeable state), the check runs of its head and of the default branch's head, and, through GraphQL (`/graphql`, or `/api/graphql` on a GitHub Enterprise server), the branches linked to each open issue. From the same refresh, the daemon also retains compact pull candidates in memory until replaced or restart: `number`, `title`, `state`, `sha`, `branch`, `draft`, aggregate `checks` (`passed`, `running`, `failed` or `unknown`), closure time (`merged_at` for merges, `closed_at` for other closures) and minimal parsed issue-link hints, excluding bodies, patches, reviews and logs; each collection read filters to all open pulls and merges or closures within seven rolling days (inclusive), including unlinked closures, and attaches `issue_key` (`{"service","source","key"}`) and the compact `issue` row (`number`, `title`, `milestone`, `labels` name and colour, `state`, `updated_at`, `closed_at`). The daemon keeps the last state of each repository a client asked for in memory until it stops. For `pull`: one pull request, its files with their patches, its commits, its reviews, the comments on its lines, its conversation (`issues/N/comments`), how far its head is ahead of and behind its base (`compare/BASE...HEAD`), the check runs of its head, and for each failed run that is an Actions job, the job (`actions/jobs/J`) and its whole log, of which only the last 40 lines its failed steps wrote are kept. These are asked with no ETag and are not put in the store of answers, so none of them reaches the database. The daemon keeps each page and its minimal link hints in memory, by repository, number and head commit, at most 64 pages and 64 MB, the oldest dropped first, until a read of the repository finds the pull request closed or at another head, or the daemon stops; `issue_key` and `issue` are joined outside the per-head cache on each request. For linked issues missing from local open rows and fresh held state, the daemon sends read-only aliased GraphQL `repository.issue(number: ...)` queries in batches of up to 100 distinct numbers per repository requesting compact fields only (no bodies), and keeps positive results and definitive misses in memory per repository (at most 2,048 entries) for 60 s (10 min while a webhook channel is connected and quiet), invalidated on delivery, reconnect or write and discarded on restart; failed lookups are not cached. For `write`: makes an issue with the title, text, labels and milestone the client sent, sets an issue's labels, sets an issue's milestone, merges a pull request, creates, renames, recolours or deletes a repository label (sending the label name, new name and colour, after reading the target label to confirm its id), edits a milestone's title, description or due date, edits an issue's title or body (after reading the target issue to confirm it is not a pull request), or uploads an image's base64 bytes (up to 10 MiB decoded) to the repository's selected image branch under `images/<sha256(id)>.<ext>` via the Contents API or orphan Git blob, tree, commit and ref creation. To find what a try whose answer was lost made, it reads the token's user (`/user`) and the issues that user made since the write was asked for, the pull request, the target label (and bounded label list when confirming a deletion), the target milestone or issue, or the raw image bytes at that path and branch (up to 10 MiB, uncached) | When a client asks for a repository or compact pull collection and what the daemon holds of it is older than a minute (ten minutes while its webhook channel is connected and quiet), or a delivery, a reconnect or a write came since; the linked branches only when the open issues or the branches changed, or ten minutes passed, or on demand (up to 20 GraphQL pages) for an open same-repository pull page that needs the linked-branch fallback with no fresh branch map held; compact issue batches on demand only for linked keys missing from local rows, held state and the per-repository in-memory issue cache; a pull request's page when a client asks for a head the daemon holds no page of, and its check runs and newly failed jobs again only when a read of the repository since saw its check runs change; a write as soon as it is logged, and up to twice more, each after looking first, when no answer came; idle adds zero requests |
| A `watch_summary` connection that explicitly follows a project's `list` | The same compact fields as `list PROJECT`, keyed by project and issue number, milestone number or a pending creation's client id. No source marks, write arguments, bodies, credentials or failure messages. | One initial set from the local mirror. The writer sends changed rows and removals after commit. Unfollowing releases this connection's rows. The last listener releases the shared projection. No extra tracker request or persistent subscription. |
| The client that sends `list PROJECT` over the socket, relay or TCP | The daemon returns open issue and milestone numbers, titles, states, tracker update times, versions and pending client ids. Issues include the milestone number, label names and colours, flow stage and stage version. Milestones include due dates. The reply excludes bodies, descriptions, credentials, write records, errors from individual writes, closed rows and pull requests. | One in-memory read on request. The database keeps each write’s acceptance number on its record and the last number in the global counters. Pruning finished records leaves the counter intact. On upgrade the database derives these numbers from the first WriteAsked event for each client id. It joins those records to their results by client id. Pending ids disappear on completion. It reconciles confirmed fields in memory until the listing catches up or ten minutes elapse, remembering settled fields on subsequent reads during that window. The read sends nothing to the tracker and stores no new event. |
| Whoever sends `repo`, `pulls` or `pull` on the daemon's socket, or calls it through `temet-work relay` | For `repo`, the state above, with `pending`: each of the repository's writes not finished or finished in the last hour, with its id, kind, metadata fields (such as title, text, labels, milestone, label action/name/colour/id, issue or pull request, image branch/extension/alt/path/url/markdown), state, times and error; encoded image bytes are never included. For `pull`, the pull request's page above: its files' patches, commits, reviews, comments, the failing lines of its failed jobs, and the resolved `issue_key` and compact `issue` row (no issue body). For `pulls PROJECT`, the compact rows above as a JSON array, without bodies, files, comments, logs or pending writes. Both pull reads can return issue summaries from the project’s separate tracker. A missing or unsupported issue retains its key with a null summary. These reads need no person token | When the command is run |
| Whoever runs `temet-work closed PROJECT --milestone M [--days N]`, or sends `closed_milestone` on the daemon's socket, through `temet-work relay` or over TCP with the token | Compact JSON rows for closed issues in milestone `M` of `PROJECT`'s tracker repository whose `closed_at` lies within the last `N` 24-hour periods (default 7) up to the daemon's request time. Each row sends four fields: `number`, `title`, `milestone` and `closed_at`. Issue bodies, comments, labels, assignees, authors, update times and pull requests are omitted. Requires no secret. | When the command is run; triggers one off-loop closed-issue list read on the project's mirror service and keeps none of the rows |
| The webhook channel a GitHub project's `webhook_channel` setting names, such as smee.io or a smee server of your own, called by the daemon itself (`crates/services/github/src/channel.rs`) | One GET with `Accept: text/event-stream` per channel, which stays open; nothing else is sent. The channel's operator receives each delivery GitHub posts to the channel for the repository's webhook, with its whole payload: for the events the webhook names, issue titles and text, pull requests, reviews, check results and the commits of a push. Anyone who has the channel's address can read the same stream. Of each delivery the daemon uses its event, its repository, the pull request numbers it names, whether it pushed to the default branch and whether its CI ran on the default branch, to choose what to read from GitHub's REST API, and keeps them in memory until the part takes them. The daemon also records the delivery ID and the fields listed under [Repository changes](#repository-changes) for changes it observes | While the setting names a channel: from the daemon's start, and again after a drop, after 1 s, then twice as long each time, up to a minute; back to 1 s only after a connection carried more than its first event or lasted 30 s |
| The address a project's `notify` setting names, through the variable (`env:NAME`) or the file (`file:PATH`) that holds it, such as a Slack channel's incoming webhook, called by the daemon itself (`crates/services/webhook/src/notify.rs`) | One POST per message, with `Content-Type: application/json` and the body `{"text": ...}`. An issue's message holds the project, the issue's id, title and web address, the stage it left and the one it entered, and the web address of each of its pull requests; a decision's message also holds the question and the option taken, and not the reason. A notice's message holds the notice's text and nothing else ("Notices", below), at most 300 characters, which can name issue titles, agents, pull request addresses and paths. One about a project goes to that project's address, and one about none to every distinct address any project names. When systemd stops starting the daemon, `temet-work daemon-failed` posts one message to each distinct address, run by systemd and not by the daemon: the machine's host name, how often the daemon started in the last 10 minutes and the line its last failed start ended with, cut to 300 characters, which can name paths and migrations. No message holds an issue's text, a review point, a plan or a brief. The daemon reads the address at each post, keeps it only for that post, and writes it nowhere: not to `events.jsonl`, `status`, the view or a problem line. Messages not yet posted are kept in memory, at most 100 for each address, and are lost when the daemon restarts | Once for each stage change of one of the project's issues, each decision an agent records with `choose` on one, and once for each notice that begins, after the change is in the database, from the daemon that wrote it. A post that fails is tried again 10 s, a minute and five minutes later, then dropped |
| GitLab, through `glab`, for a project whose `repo` starts with `gitlab:` | Reads merge requests, each one's source branch, their pipelines and jobs, and the pipelines of a merged commit; merges merge requests; for `temet-work ci`, every job of a merge request's pipeline and the log of each failed job | A merge request every 30 s while it is in review, and a merged commit's pipelines every 30 s while the next repository waits for them; merges when the loop calls for them; jobs and failed jobs' logs when someone runs `temet-work ci` |
| GitLab, through `glab api`, for a project or area whose tracker is `gitlab` (`crates/services/gitlab/src/tracker.rs`) | Reads the open issues of the type issue, each with its number, title, description, milestone and state, 100 a page; the active milestones of the project and its groups, with their due dates; and the state of an issue another depends on. Adds a note to an issue; closes and reopens issues; creates each issue an investigator files or an analyst's code change is filed as, with its title, text (including any `Filed by session ID.` line required by the project and readable on the tracker) and its milestone's id; sets an issue's title for a person's refine, and once to put the issue's number in it where the project lists `issue_types`. `glab` signs in with its own credentials, and the daemon stores none. The daemon keeps the last listing of each project's open issues in memory until it stops, to count each milestone's open issues, and writes none of it to the database | Issues and milestones at every sync, every 60 s by default (`sync_every`); notes, closes and reopens when the loop calls for them; an issue when an investigator runs `temet-work file`; a title when a person runs `temet-work refine --title`, or saves a changed title in the window's Refine dialog |
| The code host's git server, through `git` | For `temet-work change`, `docs`, `show` without `--on`, code `search` and `code`, for each project's own file (`.temet-work/config.toml`), for the check of an author's `ready`, and for the work half of each step's and agent's corpus manifest (the instruction files at its base commit, listed and read from the copy): clones each repository a read names, once, as a bare copy beside the event log (below), from `https://HOST/REPO.git`; then fetches the head of the default branch, or of a pull request (`refs/pull/N/head` on GitHub, `refs/merge-requests/N/head` on GitLab), before each read at that head, and every branch when a read names a commit the copy does not hold. git signs in with its own credential helper, such as the one `gh auth setup-git` sets up, and never asks for a password | On demand. A read at a commit the copy holds fetches nothing. Comparing functions fetches the requested branch or pull request and the default branch. The default branch's head of each project whose code host is in the build: when the daemon starts, every `sync_every` while the project's webhook channel is not connected or the last read failed, at once when the channel delivers a push to the default branch, and once after the channel connects again. The head of each pull request an author's `ready` leaves open, and the default branch's head, at each `ready` |
| GitHub's REST API, for the commits that land on a project's default branch (`crates/services/github/src/codehost.rs`, `pull_of_commit`) | `GET /repos/{repo}/commits/{sha}/pulls?per_page=100` for each commit that landed: the merged pull request that made it, of which the daemon keeps the number and the issue numbers its description closes | On the daemon that writes the project's stream, for each commit that lands on the default branch, at most 50 a read, and again for the same commits after a lookup failed |
| GitLab, through `glab api`, for the same | `glab api projects/{encoded repo}/repository/commits/{sha}/merge_requests` for each commit that landed, kept as above | As above, for a project whose `repo` starts with `gitlab:` |
| GitHub's REST API (`crates/services/github/src/codehost.rs`, `comments`) and GitLab, through `glab api` (`crates/services/gitlab/src/codehost.rs`), with the shared bare copy read through `git`, for the pull requests of an issue whose author is replaced | Once per replacement, before the new author starts: `GET /repos/{repo}/issues/{n}/comments` and `.../pulls/{n}/comments` with `since` (GitLab: `projects/{encoded repo}/merge_requests/{n}/notes`), the pull request read once, then `git merge-base` and `git log` of its ref in the copy. What came back, the commits since the old author started (id and first line) and the comments (author and the first 300 characters), is kept as one `HandoverRead` event in the log and printed in the new author's first prompt, so it reaches the model provider with the rest of that prompt | When an author that ended while its issue waited on it, was lost, or was stopped after its reminders is replaced and the issue has a pull request on record |
| The bare copy of each project's repository, read with `git` | `git rev-list --first-parent` and one `git log -z --format=%H%n%ct%n%B` of the commits on the default branch since the last one reported: their ids, parents, committer times and the commits their messages say they revert | With each read of the project's own file, on the daemon that writes the project's stream |
| Whoever runs `temet-work scores`, or calls the MCP server's `scores` tool | Group keys (brief keys, `runtime/model/effort`, stage names, workflows, projects, lesson arms, corpus manifest hashes) with counts and measures, read from every kept event; it keeps nothing and starts nothing | When asked |
| Whoever runs `temet-work experiments` on the daemon's socket, through `temet-work relay` or over TCP with the token, or calls the MCP server's `experiments` tool | Each experiment: its project, what it varies in a line (a brief variant by its role and size, not its text; a stages variant by its count of stages), its share, score, direction, size and budget, who started it (`a person`, or the id of the gate record), the gate's replay report, the ids of its members and their arms, each arm's score so far, read from every kept event, and once it ended each arm's counted members, mean and cost per issue, the interval, the cents spent, kept or reverted and why, and its outcome decision's number, option taken, maker and, when a person overturned it, the option and reason. Each rule trial with its rule's text, group and numbers, and its outcome decision the same way | When asked |
| Whoever runs `temet-work offerings` on the daemon's socket, through `temet-work relay` or over TCP with the token | Each offering: its id, project, role, score group, analyst, where it stands, its pattern, its change in a line (each piece's action, place and path, not its text; a runtime, model or effort; a code change's title; a lesson's kind), the working-set cases it expects to fix and break, each working-set case's result in both arms, each gate step with why and a person's overturn with who and why, its experiment's number and its filed issue. No holdout case is named | When asked |
| Jira Cloud, through `curl`, for a project or area whose tracker is `jira` | Searches the open issues (summary, description, fix versions, links, status) and checks the status of the issues they depend on; reads the project's fix versions with their release dates, and searches the open issues again to count each version's; comments on issues; runs the transition to Done; creates each issue an investigator files or an analyst's code change is filed as, as a Task with its summary, description (including any `Filed by session ID.` line required by the project and readable on the tracker) and fix version; sets an issue's summary for a person's refine, with a PUT of `fields.summary` to `/rest/api/3/issue/KEY`. It signs in over HTTPS with `JIRA_USER` and `JIRA_TOKEN` from the daemon's environment, gives the token to `curl` on standard input, and does not store either | Issues and fix versions at every sync, every 60 s by default (`sync_every`); comments and transitions when the loop calls for them; an issue when an investigator runs `temet-work file`; a summary when a person runs `temet-work refine --title`, or saves a changed title in the window's Refine dialog |
| herdr-core, over its local socket | Starts, reads, sends text to and stops agents' terminals, on this machine or on another machine herdr-core knows, with the initial brief of a fresh built-in session sent through `terminal.send` after startup. The start carries the environment, which holds the agent's secret (`SECURITY.md`) and, when the daemon has them, the sign-in key of an opencode agent's model provider (`OPENROUTER_API_KEY` for an `openrouter/` model, and only that provider's) and a Gemini CLI agent's `GEMINI_API_KEY` or `GOOGLE_API_KEY`. herdr-core passes the environment to the other machine for an agent there. Each terminal is labelled with `owner=temet-work` and with `program`, the first word of the program it runs (`claude`), and each agent's terminal also with the agent, group, role and event log, and with the issue it works on. Fresh interactive terminals carry the digest of the agent secret as a start identifier. A person's `temet-work assign` changes no label: a moved agent's terminal keeps the issue it started on, and the event log says which issue it works on. Before it types a message or `continue` into a built-in runtime it reads the terminal's screen (`terminal.read`), and types nothing while the input box holds text or a dialog is open; after a send whose reply says no turn started, or cannot say, it reads the screen again and presses Enter (`terminal.keys`) up to two more times while the sent text is still in the box. It keeps none of those screens. While an agent's turn tests an account paused at its usage limit, it reads that terminal's status (`terminal.get`, or `hc get` run on the agent's machine) once the turn has run 3 minutes, and again after a minute or more while the answer does not show the turn working; it keeps only that the turn ran. An agent's terminal also gets `herdr.space` (made from the group), `herdr.tab` (from the group and issue) and `herdr.name` (the agent and issue), so the herdr app shows it: one space per group, one tab per issue. An investigator works on no issue: its tab is made from the group and its role, and its name from the agent and group. Before each agent starts it also runs `temet-work trust-folder RUNTIME PATH` for the agent's folder, on the machine the folder is on (this one or another), with `CLAUDE_CONFIG_DIR` when the daemon has it, and for an agent that holds no work folder first `mkdir -p` of its readers' folder there, after, on a machine with a checkout of the agent's project, the worktree script below has made that folder a worktree of the checkout (and cloned the checkout first when the machine file gives it as `folders_in` and it is not there yet); all of these go through herdr-core's `machine.exec`. Once a minute it runs `temet-work agent-usage RUNTIME` on each live agent's machine the same way, with the agent's folder, its start time, the SHA-256 of its task for an agent started since the daemon last started, its session id when it has one, and `CLAUDE_CONFIG_DIR` when the daemon has it, and takes back the one line it prints (below). An agent started under an `[[account]]` gets that account's folder as `CLAUDE_CONFIG_DIR` (Claude Code) or `CODEX_HOME` (Codex) in its environment, in place of the daemon's own, and the trust, usage and has-session commands for that agent run with the same variable; for a Codex agent the trust command writes into `config.toml` in that folder, else in `~/.codex`. Every ten minutes it runs `temet-work signed-in RUNTIME` on each account's machine the same way, with the account's folder in that variable; that command runs `claude auth status --json` or `codex login status`, which write their own files into the folder (Claude Code `.claude.json` and `backups/`, Codex `tmp/`), and the daemon keeps the sign-in result, reason and installed plugin names in memory. For stages that require plugins it checks the default account too when selected. The runtime reads local plugin manifests, registries or filenames. A wait can name missing plugins, the runtime, machine and account. Once a minute it also runs `sh -c` with `df -Pk` on each machine that has a work folder and on this one, the same way, given the paths of that machine's work folders and the daemon's worktrees and readers' folders; of what `df` prints the daemon keeps the smallest free figure and when it was read, in memory, and none of it goes into `events.jsonl`. Before an agent starts in place of one whose program was lost, carrying on that agent's session, it runs `temet-work has-session RUNTIME FOLDER ID` on the agent's machine the same way, after the trust command, with `CLAUDE_CONFIG_DIR` when the daemon has it; that command looks whether the session's file is there (for Codex, it also reads the first line of each rollout of that id) and prints nothing but a reason when it is not. Before an author starts in a worktree or in a person's own checkout (a main folder), it runs `sh -c` with a script of git commands on the folder's machine the same way, given up to 600 s: for a worktree, `git worktree prune` and `git worktree add --detach` in the person's checkout when the worktree is missing, `git fetch origin` with the checkout's own remote and git credentials, `git remote set-head origin --auto` when `origin/HEAD` is missing, then `git checkout --detach --force`, `git reset --hard` and `git clean -fd` in the worktree, then `git ls-files` in the checkout and the worktree and `git check-ignore` in the worktree, and `cp -P` into the worktree of each instruction file of the checkout that git ignores in the worktree and neither tracks (`CLAUDE.md`, `CLAUDE.local.md` and `AGENTS.md` at the top, and the files under `.claude/rules`, `.claude/agents`, `.claude/skills` and `.claude/commands`; no settings, hooks or other file), `rm` of each copy an earlier run left whose file the checkout no longer has or the worktree no longer ignores, and a list of the copied paths written to `temet-work-instructions` in the worktree's own git folder; for a main folder, `git status --porcelain` and `git symbolic-ref HEAD`, and `git remote set-head origin --auto` when its `origin/HEAD` is missing. For a folder whose checkout the machine file gives as `folders_in` and which is not there yet, the same script first runs `mkdir -p` of `folders_in`, `rm -rf` of a working folder `folders_in/.ID.cloning` left by a clone that stopped part way, `git clone` of the code host's clone address (such as `https://github.com/OWNER/NAME.git`, with git's own credential helper on that machine) into that working folder, writes an empty mark file `.git/temet-work-setup` in it and moves it to `folders_in/ID` with `mv`; then, while the mark is there, it runs the project's `setup` with `sh -c` in the clone and removes the mark. The clone address is made from the configuration and the environment (`GH_HOST`, `GITLAB_HOST`), kept in memory and not written to `events.jsonl`. Every git command runs with `GIT_TERMINAL_PROMPT=0`, so git never asks for a password. Then it runs the project's `setup` command with `sh -c` in that folder. After an issue worked in a main folder merges, or its tracker closes it, it runs `git switch` to the default branch there when `git status --porcelain` shows nothing, and it removes a worktree the configuration no longer lists with `git worktree remove --force` and `git worktree prune`. Each script prints one line saying how it went, with the last 20 lines of a step that failed, and the daemon keeps that line and the last 5 of those lines in memory | The event subscription, opened when the daemon starts and, when it ends or cannot be opened, again after 5 s, then twice as long after each failed try, up to a minute; the rest when the loop asks for a start, a send, a stop or a screen, and with each command; the trust command before each agent starts; the usage read of each live agent whose runtime has a reader, once a minute; the disk read of each machine, once a minute and at once when its `disk_free_min` or `disk_free_stop` changes; the corpus read of each step and agent just started, once, which lists the instruction files of its runtime's config folder (`find`, a SHA-256 and the file's text, base64 on one line each) and so prints their text to the daemon, which keeps it in `texts` and nowhere else; a work folder's preparation before its author starts (the script also prints the folder's HEAD commit, which the daemon keeps as the author's base commit), again at most once a minute while it fails or finds a main folder not clean on its default branch; a main folder's switch back after its issue merges or its tracker closes it; a worktree's removal once no issue holds it, again at most once a minute while it fails, until one works. A stop that finds the terminal still live after the kill waits for the subscription to report its end, for at most 2 s, and a send to an agent only when it is idle reads the status the subscription last reported, and asks herdr-core for it only when the subscription is closed or has not reported the terminal |
| The runner on the machine named in `project-of` | The daemon sends the absolute path to the default runner for a local Git origin read. The origin, which may contain credentials, travels back to the daemon for comparison. The client gets a project id, `none` or a refusal. The daemon does not log or store the URL. No fetch runs. | Once per lookup outside configured folders, with a 10 s timeout |
| tmux, through `tmux -L temet-work-XXXXXXXX -f /dev/null` on this machine, for an agent whose `runner` setting is `tmux` | Starts each such agent in a detached session of a tmux server of the daemon's own, whose socket is named from a hash of the event log's path; types text into it as one paste and presses Enter; reads its visible screen; stops it. Before it types a message or `continue` into a built-in runtime it reads the screen (`capture-pane`) and types nothing while the input box holds text or a dialog is open; after each send it reads the screen again and presses Enter (`send-keys Enter`) up to two more times while the sent text is still in the box. It keeps none of those screens. The program and its environment, which holds the agent's secret and the variables herdr-core is given for an agent, go in a script file (below), never on a tmux command line; each tmux command runs with its environment cleared but for `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`, `TMPDIR` and `XDG_RUNTIME_DIR`. Each session holds its labels as the session option `@temet-work-labels` (the agent, group, role, issue and event log's id, with `owner` and `program`, as herdr-core's, plus the agent secret's digest on fresh interactive starts) and the turns it has finished as `@temet-work-turns`. The screen of each session is read once a second and kept only as the state it shows; nothing of it goes into `events.jsonl`. The program run to its end for a folder's trust, preparation and usage runs on this machine with no tmux, as herdr-core's `machine.exec` would run it | From the first agent the setting sends to tmux: the list of sessions and each one's screen once a second while the daemon runs; the rest when the loop asks for a start, a send, a stop or a screen |
| The program of each `[[extension]]` in the machine file, a runtime, a runner or a tracker from outside the repository, which the daemon starts on this machine as you, and which `temet-work check`, `temet-work ext test` and, once you agree, `temet-work ext install` start too (`crates/services/bridge`) | JSON-RPC lines on the program's standard input. The daemon passes it only `PATH`, `HOME`, `LANG`, `TMPDIR` and `XDG_RUNTIME_DIR` from its own environment. A tracker extension receives the project names, issue keys, comments, titles and texts the tracker part sends any tracker, and, when its `[[extension]]` names a `secret`, the token read from that variable or file at each call, in that call's `_meta.secret` only: the token is not in the program's environment, in an agent's, or in any event, and wherever the program's answer or error holds it, the daemon puts `[secret]` in its place before it keeps or shows anything. A token the program sends back in another form, such as base64, or writes to its standard error, which goes to the daemon's, is not caught. An extension with a manifest (`docs/extensions.md`, "Manifests and grants") gets a fixed `PATH` and `LANG` and only the daemon's variables the machine file grants it (from `temet-work ext test`, only the variables of your shell that `--env NAME` names and the secret that `--secret` names, with the hosts, programs and paths its manifest asks for), and any family can be sent the secrets it is granted by name, in `_meta.secrets` of each call, which are taken out of its answers and errors in the same way. Where Linux has Landlock such a program can open only the files it was granted and the system's libraries; on macOS, and on a kernel without Landlock, it can open any file you can (`docs/extensions.md`, "Confinement on Linux"). A runtime extension receives each agent's brief as the runtime adapters in this repository do (its task, model, effort, permission, session id and work folder) and the folders and session ids the daemon asks it to trust or resume. A runner extension receives each program it starts with that program's environment, which holds the agent's secret (`TEMET_WORK_AGENT_TOKEN`) and the variables herdr-core is given for an agent, each terminal's labels (agent, group, role, issue, owner), each text typed into an agent, and the programs run to their end for a folder's trust, preparation and usage. What the extension does with them is its own; temet-work keeps none of its answers beyond the state they report | From the daemon's start, and for each call while it runs; a runner extension's feed is asked for every 250 ms once the runner part follows it |
| Anthropic, OpenAI, Google, or the provider an opencode agent's model names (such as OpenRouter), through the Claude Code, Codex, Gemini CLI, opencode or Antigravity CLI sessions it starts | What Claude Code, Codex, Gemini CLI, opencode or Antigravity CLI itself sends, including the agent's brief. An Antigravity CLI agent sends its brief and session to Google, also when its model is a Claude one. An agent that carries on the session of one whose program was lost sends that session again, as `claude --resume`, `codex resume` or `agy --conversation` does, with a short message naming the issue, the role and the lost agent. An opencode agent runs a server of its own (`--standalone`) and starts with `OPENCODE_CONFIG_CONTENT` holding one permission rule for `permission` `auto` and `bypassPermissions`. An author's brief on an issue with pull requests gives each one's project, repository, number and branch, and the number and branch of one a person closed without merging. A reviewer's brief, an arbiter's brief and a running reviewer's next-round message give the same for each pull request that is not closed. A running reviewer told of a commit pushed during its review hears the new head and the head it last heard of, each by its first 12 characters. A reviewer's brief and next-round message also list the tests the round's change removes or skips and the assertions it removes, by name and line, and the plan's bug test with the merge base and head commits it ran at, its outcome at each and the last lines it printed there. Review points and the author's replies go in briefs and in the messages to running agents: a reviewer's brief and next-round message hold the points of the round before with the author's reply to each, an author's brief and fix message the points of the block its ready answers, and an arbiter's brief the latest review round of the issue and as many earlier rounds as fit in the room the rest of its brief leaves, with each point, the author's reply to it and its state, and a count of the earlier rounds, which `temet-work issue` still holds. Every brief, next-round message and fix message is held to 100 KiB: each check, kept rule, point and reply is cut to its first 1,000 characters, with a pointer to `temet-work issue` (for a rule, `temet-work status`), and those that still do not fit are counted on a line instead (`docs/commands.md`, "What a brief holds"). The checks a person gives an issue with `temet-work refine` go in its refiner's, author's, reviewer's and arbiter's briefs, cut and counted the same way, and a refiner's brief on an issue a person sent back holds the checks of the plan it replaces. A kept rule is in every brief on every project, as many of the latest as fit, with a count of the others, and a project's `investigate` setting is in every investigator's brief for its group. Each investigator's brief also holds the ids and titles of the issues a person closed in its group's projects and areas. A running agent a person moves to another issue (`temet-work assign`) is sent the brief a fresh agent of its role there would start with, after a line naming the issue it came from: as many as fit in the room the kept rules leave, from the first in the tracker's order, each cut to its first 1,000 characters, with a count of the others. An agent that runs `temet-work closed` receives every one. An experiment's brief variant, its whole text, is in the brief of each agent of its role on an issue the variant reaches (one of its variant arm, and after a keep each new issue of its project), in place of the text the project file's `[briefs]` gives that role. Every text the daemon types into an agent's terminal or passes as its task starts with `temet-work:`, so a reader of the session's turns tells it from what a person typed. Each Claude Code session the daemon starts or resumes is also told to send the header `x-session-origin` on every request it makes, to Anthropic and to any proxy in between, through `ANTHROPIC_CUSTOM_HEADERS` in its `--settings`; it holds `launcher=temet_work`, `issue=` (the issue's id; left out for an investigator and an analyst), `stage=` (the stage's name), `role=` and `session=` (the session's own id) | While an agent runs |
| The daemon's machine, over your own `ssh`, from an agent on another machine | Each `temet-work` command the agent runs (a plan, a review, a ruling, a choice) goes to the daemon's socket through `temet-work relay`, with that machine's `temet-work` build and its name (`uname -n`) and the agent's secret, and the reply comes back. A person's command from that machine carries the person token instead, when the person has copied the person-token file there. The relay asks the daemon its build, and a refusal for another build brings that build back to the agent's machine. Nothing listens on a port | While an agent on that machine runs |
| The daemon's machine, over TCP, only when the machine file sets `listen` | The hello carries the TCP token, client build and machine name (`uname -n`). Each request can include an agent secret or a person token. With `certificate` and `key` in `listen`, the daemon accepts only TLS. It presents its certificate and keeps the key local. A `tcps://HOST:PORT` client verifies the fingerprint before sending the hello. TLS encrypts the hello, commands and replies. Plain `tcp://` sends all of these unencrypted. The daemon closes a connection with a wrong token without an application reply and sends a build refusal only after checking the token. | One connection per command. The daemon logs the certificate fingerprint at startup. A mismatch shows the client both fingerprints. |
| Whoever runs `temet-work health`, or sends `health`, on the daemon's socket or through a relay | The daemon's health readings: counts over the last hour or 10 minutes of the requests that change something of each kind for each project, the refused requests, the writes of each client record (named by its kind, key and project) and those that left its body as it was, the new holders of each client lease (named by its kind, key and project), the share of the time the loop was busy and spent building views, how many views it built, and each lease that lapsed in the last hour and was not taken again (named by its kind, key and project); each with its budget; and every problem line the daemon lists, as `status` prints them. The counts, and a 64-bit hash of each record's last body used to tell an unchanged write, are kept in memory only, for at most the last hour, and none of them goes into the database. A client's `report_problem` line is kept in memory, cut to 300 characters, for at most 30 minutes after it was last sent, and is listed, logged and posted to the `notify` webhooks as any problem line is. Each health problem that opens or clears also writes one line to standard error with its key and numbers | When the command is run |
| Whoever reads `settings TARGET --json` on the daemon's socket, over a relay or through the MCP `settings` tool | Each applicable key, its value and default, and where the value came from. This can include a scope, the person or agent that set it, a group, an experiment, an escalation round, a flow file and stage, repository paths, command text and issue instructions. The daemon replies to the caller from memory. It makes no extra runner or code host request and writes no event. | When the caller requests settings as JSON |
| Whoever runs `temet-work status --json` on the daemon's socket, or through `temet-work relay` from another machine, whoever follows the view there (`watch`), and the desktop app over the daemon's socket | The state as JSON: projects and their areas, milestones, groups, the issues that are not done with their pull requests, the count of done ones in all and for each project, agents, decisions and problems. It carries what no text form does: when each issue last changed; whether each issue's review approved and its checks passed; each issue's plan checks with each one's state (`passed`, `running`, `waiting` or `failed`), and the checks a person gave it with `temet-work refine` (`person_checks`, each a done-when and a proven-by); its review rounds with each round's reviewer and verdict and each point's text, the author's reply to it and its state (`open` or `resolved`), written as `null` where the log holds none, as in a log from before states were kept (of the rounds, `temet-work issue` prints all but the reviewers); each agent's group, work folder id, start number, the runtime and model it was started with, the agent whose session it carries on when it resumed one (`resumed_from`), and whether a person assigned it to its issue (`assigned`) or took it off and it is still being stopped (`unassigned`); each issue's `assignable`, the ids of the agents a person may assign to it now; each group's stages (`does`), each issue's wait reasons (`waits`, each with a kind and words, including the branch and the holding folder's path for `branch_in_use`), direct open dependencies (`open_blockers`) and the ids and loop stages in its `dependency_chain` (both follow `depends_on` links, with `null` stages until an issue first syncs); each milestone with how many of its issues are done and in all, and its due date; the web addresses of each project's issues and code and of an area's issues, made from the names in `config.toml` and the daemon's `GH_HOST`, `GITLAB_HOST` and `JIRA_URL`; whether a person has held the daemon, with the time the hold began; whether each project's webhook channel is connected or lost; each issue's listed moves, the stages a person may move it to with `temet-work move`; each agent's own line on what it is doing (`activity`: a working agent's line, a blocked agent's reason, an errored agent's line), sent as its state line is; the id of the `[[account]]` each agent started under, without its folder; when each agent's state last changed (`state_since_ms`) and the state it held in each of the last 30 minutes (`recent`), with the time of the last event the series ends at (`as_of_ms`); and, from the latest reading of each live agent's session, the tokens in its context and its model's context window (`context`), and the tokens it has used in all, with a cost in cents where its runtime reports one while the session runs (`usage`); for each issue that is not done, what its ended agents used (`used`: for each role, runtime and model, how many agents, the tokens they added and, where a runtime reported one, the cost in cents); and, once a review verdict or an arbiter's ruling has come to an outcome, the counts of those outcomes (`outcomes`: the role, `reviewer` or `arbiter`; the `[[agent]]` id the agent ran as, `null` for a person's verdict or ruling or for an agent a person's or plan's setting made run something else; the outcome, one of `merged`, `sent_back`, `borne_out`, `overruled`, `kept` or `overturned`; and how many), summed over every issue the daemon holds, done ones too, and left out of the view while there are none. It leaves out agents' secret digests, other folder paths and settings, and also issues' own text, a plan's settings and repositories, what an author is to fix, rules and the rest of the waiting list. Problem lines and agents' state lines are sent as `status` prints them, except for work folders' paths: the lines for blocked and errored agents leave the folder out, and a path in any other of these lines is written as `folder` and the folder's id (a path that is a bare name, such as `work`, only after "cannot trust"). Whatever else such a line holds is sent, including a reset time in an agent's own words or another path. Review points, the author's replies, plan checks and a person's checks are treated like problem lines and agents' state lines: a work folder's path in them is written as `folder` and the folder's id (a path that is a bare name only after "cannot trust"), and any other path in them goes out as written. Titles are sent as written. Decision text uses the credential markers above. The view also shows whether a person stopped each agent (`stopped_by_person`) and when (`stopped_at`), and for each issue the agent a person stopped on it while it starts no agent (`stopped`) and since when (`stopped_since`). It leaves out agents' secret digests, other folder paths and settings, and also issues' own text, a plan's settings and repositories, what an author is to fix, rules and the rest of the waiting list. Problem lines and agents' state lines are sent as `status` prints them, except for work folders' paths: the lines for blocked and errored agents leave the folder out, and a path in any other of these lines is written as `folder` and the folder's id (a path that is a bare name, such as `work`, only after "cannot trust"). Whatever else such a line holds is sent, including a reset time in an agent's own words or another path. Review points, the author's replies and plan checks are treated like problem lines and agents' state lines: a work folder's path in them is written as `folder` and the folder's id (a path that is a bare name only after "cannot trust"), and any other path in them goes out as written. Titles are sent as written. Decision text uses the credential markers above | When the command is run; a request that names an agent needs that agent's secret, as for `status`. `watch` follows the whole view: the daemon sends it once at the start and again each time its state changes, on one connection. The desktop app follows the summary instead (the next row). It sends `assign` or `unassign` with the issue and the agent, as a person, when one is picked from an issue's actions menu |
| The desktop app, or whoever sends `watch_summary` on the daemon's socket, then `follow` and `unfollow` on the same connection | The summary form of the view. At the start: the daemon's line (whether it is held and since when, the time of its last timed event, how many issues are done, the counts of review and ruling outcomes), the problems, every group, every agent that has not ended and every ended one on an open issue, and one line for each project: its areas, addresses, done count and webhook channel, how many open issues are at each stage, its milestones with how many issues are done and in all, the due date and how a person ran it (state, since when, the stage a run goes up to and the times set), its issues that have an agent on them or that a person stopped (id, title, stage, milestone name and the agents), what needs a person and the one issue to start next (each with its id, title, stage, milestone name, agent and how many open issues wait for it), and the decisions that wait on a person (their question, options, the option taken, the reason and the cost to undo). It holds no issue's steps, notes, messages, reviews, plan checks, a person's checks, use or other decisions. After `follow` of a project it sends each committed repository change and each open issue's line, including wait reasons, direct open blockers and the open decision count. A wait can name the machine, the sessions or commands holding its slots, the disk's free space and limit, or a path through the blocking issues. The same words go in the full view. They omit folder paths and the bug test command. After `follow` of an issue it sends that issue's editable stage definitions including full stage briefs, workflow revision, ownership and run controls, role settings and task brief, dependency chain, newest 20 steps, notes (each cut at 1,000 characters), messages, review rounds, plan checks, person's checks, use and decisions, as the view carries them; `unfollow` of either sends a removal for what it had sent. Each later change sends only the items that changed, to the connection that follows them; a connection that follows nothing gets no issue's notes. Nothing else that `watch` sends (workflow, step, note, record, text or lease news) goes on this connection. Area milestones stay out of the summary | When the command is run, and then each time the daemon's state changes, at most once a second |
| The desktop app, to the daemon's socket, for the milestone list of the project it shows (`OWNER/NAME` projects only) | `records` of the kinds `order` and `view` and `repo` for that project when it is shown, and `set_record` and `remove_record` of those kinds: the order of the milestones and of each milestone's issues (milestone ids, which are tracker numbers or titles, and issue numbers), the folded milestones, and the names of the statuses the person hid; and `write` of kind `move` with an issue's number and a milestone's number when a person drops an issue on another milestone. It reads the milestones' numbers, and the number, title and milestone of each issue closed in the last week, from the `repo` answer. The records go to the daemon's database as other clients' records do (the section on records below) | When a project is first shown, on each choice of a status, fold or drag, and for a move every 5 s while it is pending, at most 12 times |
| Whoever sends `offers` with a project id on the daemon's socket or through a relay, including the CLI and MCP tool | The project id, full default-head commit id, the build's runtimes, model names or patterns and efforts, and the paths of referenced and present agent files. The reply leaves out file contents and paths hidden from an analyst. | Once per request. The daemon writes no event or response to the database. |
| The project's Git server for `offers` | A fetch of the default head through the shared bare copy, initialized on first use. The daemon reads the flow file and agent directory locally at the same commit. | Only on request. No other runner, runtime program or account is queried. |
| Whoever sends `search` with `project` and `words` on the daemon's socket or through a relay, including `temet-work search PROJECT WORDS --issues` | The daemon receives the project and words. The caller gets matching open issue numbers only. An analyst's results omit holdout cases. | On request a worker scans one snapshot of the titles and bodies held in memory from the last successful tracker sync. The query starts no sync, calls no tracker or code host and writes no record. |
| Whoever runs `temet-work change`, `show` without `--on`, code `search`, `code` or `ci`, or the MCP server's tools of those names | A pull request's change (its diff, or each commit with its id, author line, message and diff), any file or folder listing of a project's repository at the default branch's head, a pull request's head or a commit, the lines a search matched with their paths, the source of a function or the locations and enclosing names of calls to it, and each check's state with the whole output of each failing one's failed steps, or its summary and web address. Anyone may run them, as `issue`: they need no secret unless they name an agent. An agent that runs one sends what it printed to Anthropic or OpenAI as part of its session | When the command is run |
| Whoever runs `temet-work closed GROUP` on the daemon's socket, or through `temet-work relay` from another machine, or calls the MCP server's `closed` tool | The id and title of every issue a person closed in the projects and areas the group takes issues from | When the command is run; a request that names an agent needs that agent's secret, as for `status` |
| Whoever holds the status page's token (`~/.config/temet-work/web-token`) and can reach the address in the machine file's `web`, over plain HTTP from the daemon itself (`src/web.rs`, `src/web/page.rs`) | For each project: each open issue's id, title, stage and when it last changed; its pull requests (repository, number, whether merged, and the code host's address for it); what waits on a person (a decision not yet past its issue's merge, with its number, question, the option taken, its cost and whether a person overturned it; an approved pull request waiting for a person to merge it, with its repository, number and address; that something is wrong on an issue or a project, without what; an issue a person stopped; whether the daemon is held); and the issues done in the last 14 days with their titles. A decision's question and option are sent as their author wrote them, but for a work folder's path in them, which is written as `folder` and the folder's id. Nothing else of an agent, a work folder or path, a secret, a brief, a plan or its checks, a review point, an issue's text, a decision's reason or other options, a problem's text, or a setting. `/health` needs no token and sends only `{"store":"ok"}` or `{"store":"no answer"}` to whoever can reach the address. It is not encrypted, so `web` belongs on a private network such as a tailnet, or behind a TLS proxy. The web token runs no command and is not the TCP transport's token | Only while `web` is set: the page, the JSON view and the event stream when asked, and the page again on the stream each time it changes, with a keepalive that holds nothing but its interval whenever 15 s pass with nothing else sent |
| mike's inspect API, at the address `MIKE_INSPECT_URL` names, called by the daemon itself over HTTP (`crates/services/inspect/src/mike.rs`), only while that variable is set | Writes each note recorded with a Claude Code session id as a session note on that session (`POST /api/sessions/SESSION/notes`). Reads each ended client session step's session, by the session id the step records, with six GETs (the last three, the session itself, `file-writes` and `time_spent`, give only a token total, the most writes to one file and the wait in seconds, each left out when mike has none): `operator-turns`, keeping only the turns whose outcome is `corrected`, with each one's turn id, the person's prompt and the outcome's evidence; `verdicts?limit=500`, keeping each verdict's judge model, rubric id, verdict, quality score and rationale; and `lessons`, keeping each injected lesson's id and text, and the lesson arm mike keeps for the session, when it has one. It keeps at most 20 corrections, 20 verdicts and 20 lessons, cuts each text to 1,000 characters, and reads at most 4 MiB of each answer. Posts each ended client session step's outcome, once its issue is done, as a session note of kind `outcome` on the step's session: a title naming the step and issue, one line of what came of it, the tags `temet-work`, the issue and `outcome`, and under `data` the issue, the step's number, stage, seat and result, which run of its stage it was in (concurrent sibling stages share the same interval between ancestor visits), whether that stage ran again after that run, how many steps each stage of the issue ran, how many a person ran again, how many ended lost, stopped or failed, and, when a loop agent worked the issue, whether it merged, whether the loop closed it, its review rounds, its send-backs and how many of its decisions a person overturned. Posts each lesson an analyst offers (`POST /api/lessons`) with `project_path`, the project's checkout path on the daemon's machine, `kind`, `text` and `session_id`, the analyst's Claude Code session, and keeps the id mike answers with; deletes it (`DELETE /api/lessons/ID`) when a person withdraws the offering. | A note, when it is written. A session's read, 40 minutes after its step ended, so mike can have judged it, and again 10 minutes, 1 hour and 6 hours after a try that failed or found no verdict; a session mike does not hold is not read again. An outcome, when the issue is done or when a step ends on a done issue, and again on the same tries when it fails. Only the daemon that keeps the issue's steps reads and posts, at most 4 at once. A lesson, once, when it is offered, and its deletion once, when a person withdraws it; neither is tried again when it fails. Only the daemon that decides the global stream sends them. |
| Nothing else | No telemetry. The daemon's own network clients are the REST client above, which its webhook channels share, the webhook poster above, and the inspect client above. | |

When someone asks for a function, its callers or the functions a change touches,
the daemon reads Rust and JavaScript files from the shared bare copy. It clones the
repository on first use and fetches a requested head before reading it. The index
holds paths, blob ids, function names, ranges, definition hashes and call sites in
memory. It keeps up to eight commits and 64 MiB of index data, dropping the oldest
first. Files over 8 MiB exceed the source batch limit and stop the read. The daemon
reads the requested source from the copy and returns it only to the admitted reader.
It excludes the analyst's hidden paths before matching definitions and calls,
including when another reader already used that commit.

The daemon keeps each open issue's text from its tracker's last sync in memory, and the text of
an issue that is merging from the last sync that listed it. It prints that
text to whoever runs `temet-work issue` for the issue, or calls the MCP server's `issue` tool.
It does not write the text to the database. Nothing `change`, `show`, `search`, `code` or `ci`
read or printed goes into the database either. The same reply holds all the issue's review
rounds: each point, the author's reply to it and its state. An arbiter's brief holds the latest
of those rounds always and the earlier ones that fit in the room its other parts leave under
100 KiB, with a count of those it leaves out, and cuts each point and reply to 1,000
characters. Unlike `status --json`, the reply and the brief hold the words of each point and
reply as they were stored, with any work folder's path in them, print no control character,
and indent their later lines. An agent that runs the
command sends the text and the rounds to Anthropic or OpenAI as part of its session.

Each agent gets `TEMET_WORK_AGENT`, `TEMET_WORK_AGENT_TOKEN` (a random secret of its own,
`docs/commands.md`), `TEMET_WORK_DAEMON` when it is on another machine, and these from the
daemon's environment when they are set: `CLAUDE_CONFIG_DIR`, `HTTPS_PROXY`, `NO_PROXY`,
`NODE_EXTRA_CA_CERTS`, `GITHUB_TOKEN` and `GH_TOKEN` (`SECURITY.md`). A Claude Code agent
also gets `CLAUDE_CODE_AUTO_COMPACT_WINDOW` when the `compact_at` setting names a size for
its role, and `CLAUDE_CODE_SUBAGENT_MODEL` with `CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1` when
`subagent_model` names a model (`docs/settings.md`). They hold a number and a model's name,
and Claude Code reads them on the agent's machine.

Each agent also gets `TEMET_WORK_PERSON_TOKEN` set to empty, which tells `temet-work` in
the agent's shell to send no person token and read no file. The daemon reads no other
process: it knows who sent a command only from what the request carries. A request from
`temet-work mcp --allow read` also carries `"read_only": true`, which is not kept.

`temet-work`, `temet-work mcp` and the desktop app put the person token in a request a
person sends (`docs/commands.md`, "How the daemon knows who sent a command"): `temet-work`
from `TEMET_WORK_PERSON_TOKEN` or, on a terminal, from the person-token file;
`temet-work mcp` from the variable only; the app from the file. It goes to the daemon's
socket, through `temet-work relay` over SSH, or over TCP, encrypted with `tcps://` and
in cleartext with `tcp://`. The daemon compares its SHA-256 digest with the file's, and does not log it, print
it, or put it in a reply, the view or `events.jsonl`.

Once a minute, for each live agent whose runtime has a reader (Claude Code and Codex), the
daemon runs `temet-work agent-usage` on the agent's machine through herdr-core's
`machine.exec`. Its arguments hold the agent's work folder, its start time, the SHA-256 digest of
its task and its session id, each where the daemon knows it. For an Antigravity CLI agent they hold
only the work folder and the SHA-256 digest of the agent's secret; the command for another
runtime leaves that digest out, and a runtime from outside the repository is not sent it. The daemon itself opens no session
file. On that machine the command reads the
agent's own session file: a Claude Code agent's transcript, `projects/*/SESSION.jsonl` under
`CLAUDE_CONFIG_DIR` or else `~/.claude`, found by the session id the agent was started with;
or a Codex agent's rollout, under `sessions/` in `CODEX_HOME` or else `~/.codex`, found by the
folder and start time on each rollout's first line and by the first user message, which it
compares by SHA-256 with the agent's task. It reads the request information described below, the token counts with the
model's name (Claude Code) or its context window (Codex), and, for a Codex rollout of an agent
whose session id the daemon does not hold yet, the session's id from its first line; it prints
one line of JSON: the tokens in the context, the model's context window, the tokens used in
all, request counts when known, a cost where the runtime reports one, and that session id when
it found one. Claude Code's cost is the one its status line last kept for the session (below);
Codex reports none (`docs/findings/session-usage.md`). For an Antigravity CLI agent whose
conversation's id the daemon does not hold yet, the same once-a-minute command reads the records
its status line kept (below), finds the one with the digest of that agent's secret, and prints only that id. The daemon logs the
id once (`SessionFound`), so a lost Codex or Antigravity CLI agent's session can be resumed. The daemon keeps each live agent's latest line in memory
until the agent ends or the daemon stops, and reads them again after a restart. The command
writes nothing. When an agent ends, the daemon logs its last observed request counts,
total tokens and cost, where known, as one event
(`AgentUsed`, just before the end), so what an issue's agents used outlives them. The figure
under-counts in two cases, and both are left alone: the daemon reads a session once a minute,
so up to a minute of use at the end is never read; and an agent that ends before the first
read after a daemon restart has no line to log, so it logs none.

The same pass counts advances in cumulative output tokens on Codex rollouts.
A repeated usage record, a reset or a change to the context alone adds nothing.
An attempt without an observed output advance can be missed. The transcript
reader counts distinct request ids on assistant usage records, skipping synthetic
and API error records. It uses the first timestamp for a request. A missing id
can leave the count unknown and a missing time can leave only the total known.
The reader returns the session total, the trailing hour count when known and
the time of the sample. Request ids, individual timestamps and transcript text
stay on the agent's machine. The final sample is stored in the event and agent
row. A resumed session's count includes earlier steps in that session.

With `review_requests` set, the daemon passes a continued review step's start
time to the usage reader in `TEMET_WORK_REVIEW_STARTED_MS`. The reader returns
the number of requests since that time when every request has a timestamp.
The issue records the stage, seat, step, round, reviewer, request baseline
and whether a verdict prompt was scheduled.
The prompt sent to the reviewer names the issue and round and asks for a
verdict with `temet-work review`. The timeline records when it was queued.
If the daemon stops before delivery, it leaves the request recorded and does
not send it again. The budget check uses the same session read.

When [`sandbox`](settings.md#claude-code-sandbox) is on, the agent's brief carries writable
folder paths and the clone and configured host names to its runtime. Claude Code receives
these lists and the provider host in `--settings` on the agent's machine at start and
resume. The clone address contributes only its host, without login details or repository
path. The daemon records `sandbox` and `sandbox_hosts` like other settings.

Each Claude Code agent starts with `--settings` naming `temet-work statusline claude` as its
status line, run by the path in `TEMET_WORK_BIN`, which the daemon sets to its own
`temet-work` for an agent on its machine. Claude Code runs that command with JSON on standard
input, which holds the session's folders, model and cost. The command keeps only the session's
cost (below). It then reads `statusLine.command` from the project's
`.claude/settings.local.json` and `.claude/settings.json` and from `settings.json` in the Claude
home, and runs the first it finds with the same input, so the person's own status line sees
what it saw before; nothing of those files is kept. The running cost it keeps per session
holds an analyst to its budget (`docs/commands.md`, "The analyst and its offerings").

Each Antigravity CLI agent starts with `--settings` naming `temet-work statusline agy` as its
status line. Antigravity CLI runs that command with JSON on standard input, which holds the
conversation's id and folder and also the account's e-mail address, its quota and the path of
the transcript. The command also reads the agent's secret from `TEMET_WORK_AGENT_TOKEN` in its
environment, which it inherits from the agent. It keeps two values for a conversation, in
`sessions/agy-CONVERSATION.json` under `~/.local/state/temet-work/` on the agent's machine:
`folder`, and `launch_sha256`, the SHA-256 digest of that secret, which the daemon already logs
when the agent starts. The secret itself is not written. The command writes the file once and keeps
nothing else of the input. A file unchanged for 30 days is removed when the next
conversation's is written. The command then reads `statusLine.command` from
`~/.gemini/antigravity-cli/settings.json` and runs it with the same input; nothing of that file
is kept. Before a lost agent's conversation is resumed, `temet-work has-session` reads the
record and looks whether `conversations/CONVERSATION.db` is in `~/.gemini/antigravity-cli`; it
does not open that file.

The daemon reads no account's usage and keeps no usage limit. Logs and databases from older
builds may hold the usage windows and limits those builds read (`UsageRead`, `LimitReset`,
and facts of kind `limit` and `usage`): the daemon reads past them and keeps nothing of them.

Once a minute the daemon also reads the free space on the disks of each machine's work folders,
through herdr-core's `machine.exec` on that machine: `df -Pk` on each work folder there and on
the daemon's worktrees and readers' folders, or on the nearest folder above one that does not
exist yet. It keeps the smallest free figure of each machine and the time it was read, in memory,
until the machine leaves the configuration or the daemon stops. The limits come from the machine
file (`disk_free_min` and `disk_free_stop`). When a reading first falls below `disk_free_min`, each affected project's
feed records a `low_disk` change with the machine name, free bytes and limit. The feed keeps
the limit while low and the time of entry or recovery through a restart. Project followers
receive the change. A schedule that matches the change can also retain those
fields in its queue and run. Regular readings stay in memory. A machine below a limit is listed
under Problems, with its name, its free space, the limit and the ids of up to ten issues that wait
for it, and that line goes where every problem line goes: standard error, `status`, the desktop
app and, when a project names one, the `notify` webhook. `temet-work status` lists each machine
with its free space, its limits and the same issues. The view sent to the desktop app has the
limits, which one holds the machine and the ids of every issue waiting for it.

The same disk request also runs `du -skx` on each prepared author worktree whose
issue this daemon coordinates. The path goes to the runner as an argument. The
reply identifies the argument by position and gives allocated blocks or an
unavailable result. The daemon keeps these sizes in memory while the issue holds
the same worktree. A failed combined read leaves the last sample in place and the
next scheduled read checks free space alone.

The health command and issue detail return the counts by session and review
stage and the worktree sizes. A problem can include an issue, step, stage, agent,
machine, folder id, reading and limit. It goes to the same recipients as the disk
problems above. The [project limits](settings.md#work-reported-under-problems)
govern when it clears.

Each read of a project's own file also reads its stage file, `.temet/flow.toml`, and each
role file that file names, from the bare copy at the head of the default branch. Their
whole text is stored in the database as the project's settings (`flow`, and `agent.NAME`
for each role file), set by "project file", and listed by `temet-work status` under
Settings. The stage text of each role goes into the brief of each refiner, author, reviewer
and arbiter on the project's issues, and so to their model's provider. A project with no
stage file stores nothing more: its briefs carry the default stage text built into
temet-work (`stages/default/`).

The event log and stored issues keep the stage name and execution, review
rounds, reviewer seats, their agents, starts and verdicts, and the arbiter's
ruling, including points to fix and which review the fix will pass. Each review
stage references its last verdict so later rounds can address open points.
A single code reviewer's verdict can include change size, files opened and
elapsed review time. A stage
result references the producing agent's result note. Reviewer and arbiter
briefs can include that note's text, the stage and role instructions and review
points. The configured runtimes and their model providers receive this text
even when the review runs before a worktree or pull request exists.

A note (`temet-work note`, `docs/commands.md`) is stored in the database with its issue, kind,
the stage and review round it was written in, the step number its writer named or the agent's open step number, the
writer's agent id and Claude Code session id, and the commit at the head of each of the
issue's pull requests then. Its text holds what
the writer wrote, at most 1,000,000 bytes. A note is never changed or deleted; a later note may
replace it, and reads leave the replaced one out. It goes to the agents that need it in their
briefs and messages, and so to their model's provider, and to whoever runs `temet-work notes`
or `temet-work issue` on the issue, or searches the notes, on the daemon's socket or through
`temet-work relay`. The view carries each open issue's notes, each cut at 1,000 characters.
Each note, with its whole text, also goes to every client that follows the view (`watch`)
when it is written.
When the daemon's environment sets `MIKE_INSPECT_URL`, each note written with a Claude Code
session id is also sent once to that address, as a mike session note on that session: its
kind, its issue, its text, its stage and round, and the pull request heads it names. mike
keeps it with that session's captured turns, so whoever reads that session in mike reads it.
Nothing is sent when the variable is unset, and a note that fails to send is not sent again.
The same address is where the daemon reads each client session step's corrections, verdicts and
lessons, and posts each client step's outcome once its issue is done ("Where it sends data" above
lists every field). What a read found is kept on the step (`feedback`, below), and that an
outcome was sent, or why its last try failed, too (`outcome_sent`).

### Issue summaries

At tracker sync the daemon hashes the full body and keeps its SHA-256 and up to
8 KiB of the body per issue. Each change goes in the event log. PostgreSQL keeps
the current excerpt, fingerprint and change time, the attempted fingerprints,
the latest successful summary, any failure with the text of its call and the shared call
budget as facts.
Earlier excerpts and successful answers remain in the event history. Setting
`summaries_per_hour = 0` stops new model calls and leaves this storage in place.

The runtime selected by `summary_model`, else by a `[[route]]` for summaries, and its provider receive the issue title
(up to 1 KiB), excerpt, stage, workflow stage names, step statuses and latest settled step result
(up to 1 KiB). The daemon masks recognized credential formats in the title,
excerpt and result. A runtime extension that advertises one-shot calls receives
the same prompt and model. The provider and extension can keep their own copies.
The issue line exposes the short text. The full view and followed issue detail
also carry the sentences and stage lines.

Built-in calls run in a private temporary directory with a restricted environment,
which includes the daemon's `HTTPS_PROXY`, `NO_PROXY` and `NODE_EXTRA_CA_CERTS` when
they are set. Codex, Gemini CLI and opencode get a fresh home in that directory. Codex
runs in ephemeral mode with a temporary copy of its sign-in file when present. Gemini
CLI and opencode can write runtime files under the temporary home. Claude Code uses
print mode without session persistence, with the real home folder, the user's name and
an empty config folder in the temporary directory. It signs in with the machine's own
Claude Code login, or with an API key or token the daemon has. It reads that login where
it is kept and can refresh it there, and the daemon makes no copy of it. The daemon
removes the temporary directory when the call returns. A crash can leave files behind.

For a failed call the daemon keeps the kind of failure and one line of text, at most
240 bytes: the first line that is not blank of the program's standard error and, when the
program exited with a failure, that of its standard output, or the operating system's
reason when the program could not be started. A program that failed after the model
answered can leave a line of that answer. Terminal escapes and control characters are
removed from it. Recognized credential formats, also right after an escape, and the user
and password of a web address are masked in it first, and nothing else is. The rest of
what the program wrote is dropped. The line is kept in the event log and in the issue's
summary history in PostgreSQL, until a later call for the issue replaces it in the
history. It is part of the problem's line, which everyone who can read the daemon's view
sees: `status`, `watch`, `watch_summary`, `health` and the desktop app, and not the status
page. As any new problem line, it is also written to the daemon's standard error. The
notice of the failure leaves the program's line out: it names the issue and the kind of
failure, and that is all every project's `notify` address gets ("Notices", above). A call
through a runtime extension leaves no text.

After a program that exited with a failure, the daemon runs the runtime's own sign-in
check once (`claude auth status --json` for Claude Code, `codex login status` for Codex).
It keeps only whether the call is known not to have reached the model.

### Issue creation

The daemon stores the issue body, including any required `Filed by session ID.`
line, and sends it to the tracker where issue readers can see it. A mirror
write also keeps the client ID, repository, blocker numbers, resolved project
and requested workflow controls and stages. Workflow definitions stay in the
daemon's store. The daemon reads any missing role files at the project revision.

The write record and event log keep the tracker number and URL, dispatch and
retry times, confirmed links and errors under that ID. For each distinct
blocker GitHub receives a lookup by issue number and a blocked-by request with
the numeric API ID. After a lost answer or a conflict the daemon reads the
blocked-by list to verify the link. Clients reading the repository see the
receipt and confirmed links in `pending` along with any error. The usual
finished-write retention period applies to the record. The events remain.

### Repository changes

A project's history and live feed carry project and change IDs, time, source and
kind. Depending on the kind, they also carry issue or pull numbers, milestone names,
labels, branch names, commit IDs, check names and run IDs. Readers of the project
can see those names. For a new GitHub push with two usable endpoints the daemon sends the
repository and both commit IDs to GitHub's compare endpoint once. The feed keeps
up to 100 commit IDs and a completeness flag. The change feed omits commit messages, issue text, raw webhook payloads,
signatures and credentials.

The store keeps observations alongside the history so the next daemon holding
the project can recognize a repeated delivery. Those records include the service
and repository or tracker name, the initial sync time, issue state and label
membership, pull state, branch heads, both commit IDs for each branch move,
check run identities and results, and delivery IDs. The store records which
observations produced a public change. These records survive restarts and
claim transfers. Project followers receive the public change once it commits.
The observations stay internal.

### Record versions and command progress

Issue rows hold a record revision and milestone run facts hold a revision for the run
and its scheduled actions. Setting revision facts hold the scope, role, bound setting
key and revision, including after an unset. Mirror revision facts hold the canonical
repository, the kind and numeric id of the object, and its revision. A mirror write row
holds its reservation number with the existing write data. These revisions are part of
the durable state daemons load and use for claim handover. Setting and mirror revision
facts are retained after deletion of the setting or expiry of a completed write.
The mirror part keeps hashes of editable fields from the latest repository observations
in memory. It sends the derived version with each editable object in a repository reply.

Versions go to clients that read the records, including app issue and milestone views,
followed issue details, setting and workflow reads and mirror clients. A guarded request
carries the expected version or an explicit force flag. On a conflict the direct reply
and command progress carry the current version.

Connected `watch` and `watch_summary` clients receive the command id, the progress
state and a sanitized refusal reason. Daemons on the same store relay those fields in
PostgreSQL notifications with the originating daemon's name. The progress feed has no
rows in the database or event log. Its payloads omit the sender's credentials, command
arguments, record values, message text and raw service errors. The command's existing
direct reply and mirror status remain available through their usual request paths.

Readers of `status --json`, `watch` and `watch_summary` see the effective stop name
(`workflow_stop`), its state (`workflow_stop_state`) and workflow waits on each
issue line. A `workflow_manual` wait says the issue is paused or names the stage a person
has to start, a `workflow_stop` wait names the stage it stops at, and a `stage_failed` wait
names the stage that failed after the merge. These fields come from the existing workflow and
execution records. Waiting alone triggers no new request or write.

For `start ISSUE --stage STAGE` the CLI normally reads the issue revision and sends
`start_stage` with the issue id, stage name, expected revision or force flag,
client id and the usual person credential. The reply confirms the request with
the new revision or explains the refusal. A stale revision returns `changed` and
the current revision. Watchers receive the usual transient progress by client id.
Issue details, including followed details, give each stage a `can_start` flag
and an optional `start_refusal`. Older rows default to false with no reason.

For a session the issue stream records `StageStartRequested` with the issue id, stage, role,
round, execution generation, fix generation and the recipient agent id for a
delivery. The issue selection keeps the pending request through preparation,
bound to the resulting execution. It clears on launch, delivery or supersession.
Request and fix counters remain in the issue. The request event contains no
credential, checkout path or copy of the fix text.

For a review the request also records the outstanding seat names or the arbiter
role. A code review includes each unmerged repository’s pull number and head
commit. The issue object retains the remaining seats until each start is
acknowledged or the request expires. A rebase by this request updates its head.
Replay and object loading use the same remaining work.

The issue stream and object keep pull readiness by repository, pull number and
head, with draft and conflict flags and the check state. If the host reports
a merge or omits the head, the stream marks the previous observation as
withdrawn and the issue drops it. A failed stage check
also identifies the repository, commit and stage. These fields contain no
checkout paths, credentials or check output. The daemon uses the usual pull
and CI reads while a submitted review or an approved merge waits. Following the issue adds no code
host request. Clients see the refusal reason, which can name a repository,
pull number or stage. The normal session, step and brief records apply.

For a run stage, `StageStartRequested` records the issue, stage, round, execution
and fix generations, request number, repository, command, optional check, machine,
timeout and input (default branch, pull head or merge commit). The issue keeps
the target until admission or cancellation. The pre-merge step or project queue
then identifies the execution for recovery. Each covered issue gets a result
note with the actual commit, outcome and bounded output tail. Pre-merge notes
include the exit code and whether the command or check finished last. Failed
post-merge script results include the exit code when available.

For a merge stage, `StageStartRequested` records the issue, stage, round, fix
generation and each unmerged repository with its pull number and reviewed head.
The issue keeps the request and the merge execution it applies to until the last of
those pull requests merges or the request expires. The check, merge and result
records are those of an automatic merge (see "Checks before merges"). Refusal
reasons in the stage row and the reply can name a repository, pull number or machine.

A client following a closed issue receives its revision and stage rows,
including start eligibility and any refusal reason. The issue stays off the
open board.

For a closed issue the same request reserves a discussion agent id. The issue
keeps its request counter and the pending stage until launch or failure. The
agent row links the stage and request number. The usual session slot records
apply. A failed attempt before terminal reservation records `DiscussionFailed`
with the issue, stage, request number and reason. Terminal failures use
`AgentNotStarted`. Problems shows the reason.

The selected runtime receives a fresh discussion brief with the issue id,
title, source, closure, stage and readers context. It includes up to four
available pull references and four loaded plan checks, plus commands to read
the issue, thread and notes. It fetches no history to compose the brief.
The selected runner prepares the usual readers folder and runs the trust
program when supplied. It receives the working directory, program, environment,
terminal labels and ordinary agent credential on the chosen machine.

The usual launch records keep the agent, role, group, machine, runtime, model,
effort, account and session id when supplied, the credential digest, brief
text key and available base and issue text key. The text store keeps the
corresponding texts. Person ownership, pending launch, settlement, usage
and exit use the ordinary session records. The issue stays closed and the
discussion adds no workflow run or tracker write.

When a workflow blocks a transition, the issue record keeps the pending stage,
previous phase and any revision round or waiver. A deferred submission retains
the submitted paths, change sizes, changed tests, base and head commits and
preparation jobs. Review checks waiting for a parallel stage keep their stage,
repository, head and command settings. These use the issue's existing storage
and retention rules.

The workflow CLI sends a person-authenticated `preview_workflow` with the issue ID,
run or wait, whether to include blockers and whether to keep, set or clear the stop.
Unless this is a dry run, a successful preview leads to one `apply_workflow` to the
same daemon with the same controls, a client ID and all previewed IDs with their
versions or a force flag. Neither request fetches issues or roles. Each reply sends
the caller every targeted workflow, including stage definitions, any saved role
text and commit, planner ownership, mode, stop and version. The preview and member
list are transient. The ordinary command log records the sender and command name
for an apply or a refusal, with the outcome or refusal reason.

Apply progress reaches both watch forms as described above. Only changed workflows
produce saved events and rows. Full-view followers receive one workflow reply per
committed change. Unchanged issues still participate in the shared store's claim
and sequence checks. Preview, refused changes and unchanged rows produce no workflow news.


The plan row and `PlanWritten` event keep the declared labels, function names and
dependency ids. The issue row keeps its own copy of the latest plan's function names
and repository ids, which stays after the issue closes so that `functions` answers for
it. It also keeps the revision, the pending comparison, the prior repository and
function pairs while a revision is compared, known labels and links, confirmed additions, pending confirmations, removals and human deletions.
It also keeps write times, failure counts, messages and retry deadlines. The event
log records comparison completion, changed observations and publication results.
The refiner sees the prior declarations. `functions` returns function names and
visible matching issue ids from the in-memory index.

The tracker part checks the current issue before writing. It sends missing labels
and blocker ids to the tracker. GitHub also receives a lookup for each blocking
issue and its numeric id on link creation or deletion. Text edits send the current
description with individual dependency or Related lines added or removed, preserving
other text and Jira document nodes. Bridged trackers receive just the line changes.
No description is copied into a plan publication event. Function comparison calls
no tracker or code host. Related lines identify issues without naming functions.
The daemon keeps one row per issue in `temet_work.workflows` for each workflow set
through `apply_workflow`, `set_workflow` or a refiner's `plan_stages`. With `plan ISSUE --stages -`,
the CLI sends the issue id to read the workflow version, then submits that version,
the checks, labels, functions, dependencies, settings, repositories, bug test and stages together using
the same credentials.
The daemon derives ownership from the writer. It rejects a conflict without
recording new settings, stages or a plan. Keep secrets out of stage text.
The row holds the checked stage list (at most 64 KiB of JSON)
or `null`, whether the planner wrote it, whether it runs, its optional stop and the
time of the change. Stages can contain stable keys, explicit kinds, briefs,
reviewer and model settings, tool names, machine names and commands to run or
check. The daemon updates references to renamed stages and drops `renamed_from`
before storage. For issue roles outside the project cache and built-in set, the
daemon reads up to 32 distinct files from the repository at the applied project
commit. The row and the save event keep the full file text in `agents`
(up to 64 KiB per file and 256 KiB total) and the commit in `agents_commit`.
Replay restores them. The role body without its header goes into the session
instructions. Clearing the stages removes the files and commit from the row.
A later set replaces the row. Older rows can contain unchecked JSON, including
prompt text, which stays readable until the list is replaced or cleared. Each
accepted set also writes the whole record to the event log. A desktop stage
edit uses this same row and records a `WorkflowSet` event. Replacing or clearing
the list leaves those events intact. A save that carries a rename across a
started execution records the validated old and new names in `WorkflowRenamed`.

The issue row also keeps the selected definition, name, workflow version when
available, round and execution, including the brief, referenced role files,
model settings, seats, revision target and commands. The review state keeps
answers and approvals. A clear leaves started and completed selections in
place for the round. The daemon sends the selected role body and stage brief
to the session as applicable. At merge it keeps each repository's selected
check and commands on the issue, including machine names and timeouts.

Every daemon on the database loads every issue's workflow,
done or open, and keeps it in memory. It goes to whoever sends `workflow` on the daemon's
socket, through `temet-work relay` or over TCP with the token, and to every client that follows
the view (`watch`) when it is set. An experiment's stages variant is given in the answer to
`workflow` for each issue it reaches that has no stages of its own (below). No agent's brief or
message carries it, and the view does not.

The daemon keeps one numbered history per issue. For each agent it starts on the issue
it records the flow stage, loop phase, round, agent id, role, machine, runtime, model,
effort, session id, start and end times, result, result note id and verdict or ruling.
The start records why it chose a fresh session, which agent and session it resumed,
why the runner could not resume it (which can include a file path), or that the agent
continued into another round. The result can name the agent that replaced it. The merge
has a command step without an agent. These steps come from the logged events, including
the fresh reason on `AgentStarted`. At startup the daemon reads earlier work once per
issue that lacks its loop steps. It records the existing steps and the recovered work
together in `StepsFolded`. Pruning
agent state changes leaves the steps in place. Anyone who can read `runs` can read the
loop steps grouped by phase. Loop steps trigger no session read or outcome post to mike.

An issue's steps (`docs/commands.md`) are stored in the database, one row per
step in `temet_work.steps`: the stage's name, the seat of the stage it runs in when the client
named one, whether it is a session or a command, the name
of the machine that runs it, when it started and ended, until when its machine last renewed
it, how it ended (the id of a note, or that it was lost, stopped or failed, with the reason the
client gave), its version (a count of its changes, its end and its loss), what it started with
(the keys of its stage brief and of the issue's text at the last sync, its runtime, model, effort
and session id as the client sent them, the base commit the daemon filled from the pull request's head or the default branch's, and its corpus manifest: for each instruction
file its runtime loaded, from the config folder and from the work folder at the base commit, the path, the SHA-256 and
the size, with the reason when a half could not be read, and never the file's text), and the body as the
client sent and changed it, at most 1,000,000 bytes of JSON, whatever it holds. A client session step
also keeps what the read of its session in mike found (`feedback`): whether mike held the
session, why the last try failed, when it was read, whether the judge had given a verdict,
each corrected turn's id, the person's prompt and the evidence, each verdict's judge model,
rubric, verdict, score and reason, each lesson's id and text, and the lesson arm; the number of tokens the session used, the most times it
wrote to one file and the time it waited, in milliseconds (counts and times only, no text); and
when its outcome was sent to mike, with why the last try failed (`outcome_sent`). Each is
also an event in the event log, `StepFeedback` and `StepOutcomeSent`, with the same record, and
neither changes the step's version. An imported step also
keeps the machine and number it had there. Each client start, change, end and loss is also an event
in the event log, with the same record. Each `import_steps` is one event, `StepsImported`,
holding the issue and every step it then has, each with the same record and its old machine
and number. A renewal is no event and writes no row: the daemon that holds the issue's claim
keeps it in memory only, so the stored `until_ms` is that of the step's start, import or last change.
The core reads none of the body. Nothing deletes a step except a later `import_steps` for the
same issue before any step on it was started on the daemon, which numbers the imported ones
again. Every daemon on the database loads every issue's
steps and keeps them in memory. Whoever sends `steps` on the daemon's socket, through
`temet-work relay` or over TCP with the token can read them. The view and the detail of
a followed issue include its newest 20 steps, including client bodies, `feedback` and
`outcome_sent` when present. A client that follows the view (`watch`) also hears each
client step start, change, end and loss and all steps on import. No agent's brief or
message carries the feedback or outcome fields.

A stage prompt can send earlier steps, their results, checks and notes to the
selected runtime and its model provider. For review and arbitration it can
also send commit subjects, patches and source code from the code host's copy,
including deleted functions and changes since an earlier round. The daemon
applies its credential redaction before fitting and hashing the prompt.
Unrecognised secrets and other private information can remain.

The step and its events name each part by source, byte count and project
`sha256:` text key, with the round and pull request heads. The same text
shares one immutable, claim-free row in `temet_work.texts` within a project.
The access and retention rules below apply to those rows, including prepared
alternatives for a resume that never ran. The step records delivery on a
successful start or send and identifies which alternative reached the agent.
Each delivered result points to its source note, the producing step when
known and the byte range in the saved prompt part. The step keeps its first
read when the note changes. The read checks issue and text access before
loading any saved text. A replacement marks affected steps stale. The issue
history keeps the edit ID, reader step, agent and known session ID with a
redacted excerpt of the old and new text around the change. The daemon sends
the excerpt to each reader, including its runtime and model provider, once
per edit. An ended reader can receive it only by resuming the same session.
The message record keeps the acknowledgement or the reason delivery failed.

A person asking for a preview receives the redacted text over the daemon's
connection. The read can fetch the code host's copy and populate its function
index. It creates no step, prompt text row or delivery event.

A step's corpus manifest and an agent's are read at their start. The config half lists the files the runtime loads from its config folder on the agent's machine (the folder the start program names, else the runtime's default): CLAUDE.md, rules, memory, skills, agent files, commands, hooks and settings for Claude Code; AGENTS.md, config, prompts and skills for Codex. The work half lists the project's AGENTS.md, CLAUDE.md and the runtime's folder in the repository, read from the code host's copy at the base commit. The ignored instruction files copied from a checkout into its worktrees and the readers' folder before an agent starts there are on the agent's machine only and are not in it. Each agent's own start also keeps its effort, its runtime, model and session id, the keys of its launch text and of its issue's text, and its base commit, in its row in `temet_work.agents`; where each passage of that launch text lies in it is kept as a text of its own beside it, under the launch text's key followed by `/spans`: a JSON list of each passage's name and two byte offsets, none of the brief's text, written once when the launch text marks any passages, with a `TextKept` event that holds only its project, key, version and time and marks it on every daemon; a work folder's row keeps the commit its HEAD was at when it was prepared. The text of the person's own instruction files (CLAUDE.md, rules, memory, skills, agent files, settings and the project's AGENTS.md), of each stage brief and launch text and of each issue's text is kept whole in the database, in `temet_work.texts`, under the issue's project and its `sha256:` key (the SHA-256 of its bytes, so each distinct text is kept once). It is never deleted, and it is read by whoever sends `text` on the daemon's socket, through `temet-work relay` or over TCP with the token: anyone who can reach the socket or the relay can read it. It is in no event and in no log: an event holds paths, hashes and sizes only. The immutable text mark uses version 1 and timestamp 0; the step and agent retain the time of the run. Such a key is the daemon's own: `keep_text` refuses it, no event goes with the text, and no claim covers its row. Every daemon on the database keeps a mark of each in memory.

For `temet-work order`, the client asks the daemon once for the version of one
project's saved list. The answer includes the tracker repository name. The client
then requests one ordinary `repo` snapshot through the same authenticated transport.
That reply can include issue text and recently closed issues. The edit sends only the
project, numbered move, position, member numbers, expected version and the usual
identity and progress fields. The daemon makes no tracker write. There is no polling
or new idle request. The existing record storage, event log, follower access and
retention rules below apply to the saved list.

A client's records and texts (`set_record` and `keep_text`, `docs/commands.md`) are stored in
the database. A record is one row in `temet_work.records`: its project (empty for the
machine's own), its kind and key as the client named them, its version, when it was set, and
its body as the client sent it, at most 65,536 bytes of JSON, whatever it holds. A text is one
row in `temet_work.texts`: its project, its key, its version, when it was kept, and the text,
at most 1,000,000 bytes. `temet_work.record_versions` holds the highest record version each
project has given. TemeT keeps in them what its sessions were given and wrote: their prompts'
context and their commands' logs. Each set and each removal of a record is also an event in
the event log, a set with the whole record and its body, a removal with the project, kind,
key, version and time. Each keep of a text is an event with its project, key, version and
time, without the text. A later set replaces a record's row and `remove_record` deletes it;
a later keep replaces a text's row, and nothing deletes it. Every daemon on the database
loads each record's and text's project, kind, key, version and time, and keeps them in
memory until it stops, so that memory grows with every key a client has kept (a removed
record's goes). The daemon retains the exact bodies and versions of `order` records at
`milestones` and `issues/…` for editing. It also keeps the issue numbers for scheduling.
It loads other records without bodies and texts without content. It reads the database
for each `records` and `text`. They go to whoever sends `records` or `text` on the daemon's socket,
through `temet-work relay` or over TCP with the token: anyone who can reach the socket or the
relay can read them. A record goes, with its body, to every client that follows the view
(`watch`) when it is set, and without its body when it is removed; a text's project, key and
version, without the text, when it is kept. No agent's brief or message carries them, and the
view does not.

TemeT also keeps project records of kind `issue_thread`, keyed by issue number, for
workflow activity and retry checkpoints. Each holds the stage states and their update
times, failed start counts and times, retry deadlines, and up to 48 recent state changes
with stage, time, step number, reason and attempt count. Stage checkpoints also retain up
to 16 recent step numbers and session references, including agent/program, machine, terminal,
start time, completion and resume metadata. Notes and transcript bodies are not copied into
these records. A reason is at most 600 characters
and can contain part of a runner or command error. Earlier changes leave the recent list,
with their count retained, but each saved snapshot remains in the event log under the
record policy above. These records have the same access as other project records; TemeT
shows them in the issue's Activity card and its `thread` command. No new message to an
agent or GitHub comment is sent for this history. The read command joins up to 48 session
references and note previews (at most 600 characters each) from existing step storage, plus
cached issue metadata and moves. The Activity card uses already loaded records, with a
one-issue derived cache; failed reads preserve the last successful data and show its stale
state. Fresh and resumed sessions are told how to read the thread. Native agents use
`temet-work thread`, an alias for the existing timeline read with the same access and cache.

A project's leases (`take_lease`, `docs/commands.md`) are stored in the database, one row per
project, kind and key in `temet_work.leases`: the kind and key the client named, the name of
the machine and the process id of the process that holds it, its epoch (a count of its
holders), and until when its take gave it. A given or lapsed lease keeps its row, with its
epoch, and no machine or process id. Each take by a new holder, each give and each lapse is
also an event in the event log, with the same record. A renewal, and a take by the same
holder again, is no event and writes no row: the daemon that keeps the project's leases holds
the new term in memory only. Nothing deletes a lease. Every daemon on the database loads every
project's leases and keeps them in memory. They go to whoever sends `leases` on the daemon's
socket, through `temet-work relay` or over TCP with the token, and to every client that
follows the view (`watch`) when one is taken, given or lapses. No agent's brief or message
carries them, and the view does not.

An experiment (`temet-work experiment start`, `docs/commands.md`) is stored in the database,
one row per experiment in `temet_work.experiments`, as rules are: its number, its project, its
variant (a brief variant's whole text, at most 64 KiB; a corpus variant's name; a runtime, model
or effort; or a stages variant's JSON as the person gave it, at most 64 KiB), its share, score,
direction, size and budget, who started it (`person`, or the id of the gate record that started
it), the gate's replay report, when it started, its members with the arm each joined, the
cents its members' agents have cost while it ran (from their `AgentUsed` readings), its
state, and once it ended its result (each counted member's id, value of the score and cost in
cents, each arm's means, the interval, the cents spent, kept or reverted and why), the number of
its outcome decision and when it ended. Three events in the global stream hold the same:
`ExperimentStarted` with the whole experiment, `ExperimentAssigned` with the experiment, an
issue and its arm, and `ExperimentEnded` with the result. Its outcome is a decision of the kind
`experiment`, in the global stream, which every daemon loads even when the issue it names is
done. Nothing deletes an experiment. Every daemon on the database loads every experiment and
keeps it in memory. It goes to whoever runs `experiments` (above). A brief variant goes into
the briefs of the agents it reaches, and so to their model's provider (above), and a stages
variant to whoever reads `workflow` for an issue it reaches with no stages of its own. The
view carries no experiment.

The database has a schema of views, `temet_work_read`, for the role `temet_work_read`, which
may read them and nothing else: each issue's stage and title, each note with its text, each
decision (its body, so a ruling's outcome and the `[[agent]]` id its arbiter ran as too), and each event's time, stream, kind, project, issue and agent without its body. A
person or a tool given that role's password reads those. A daemon loads only open work: a
done issue's plan, review rounds, notes, decisions and ended agents stay in the database and
are read when `temet-work issue`, `notes`, `decisions` or `timeline` asks for them. The
daemon keeps up to 4 MiB of the answers to `notes`, `decisions` and `timeline` in memory,
the least recently read going first, so a repeat does not read the database again; an
issue's answers go once the daemon commits an event on it, a search's once it commits a
note, and all of them when a prune lets something go. They are not written anywhere. The
`runs` read, which the window's Stages card sends, reads one issue's events of the kinds a run
is built from (agent starts, ends and errors, pull request, review and check results,
rulings, moves and merges) and the answer, who ran each stage on which machine and model and
from when to when, goes into the same cache; the read stores no additional records. When a
done issue is reopened, its rows are read back into memory before it is worked again.

### Eval cases

A person's `temet-work cases build PROJECT` (`docs/commands.md`, "Eval cases") makes the daemon
read, write and run the following, for that project alone and only after a person asked:

- From GitHub's GraphQL API, with the token above: every closed issue of the repository, with
  each close and what closed it: a pull request's number, whether it merged, when, and the
  branch it merged into, or a commit and the pull requests it belongs to; and every merged
  pull request, with the issues it says it closes and whether each is closed, since an issue
  closed through the API once its pull request merged has a close that names no closer. Then,
  for each case,
  the pull request's head, merge commit and merge time, through the REST read of one pull
  request the daemon already makes.
- From the tracker (GitHub's GraphQL API): the issue's body and the full text of each of up to
  100 edits of it, with when each was made, to find the text as it stood at the merge. Only
  that one version is kept.
- Through `git` in the project's shared copy: a fetch of the default branch and of the pull
  request's ref (`refs/pull/N/head` on GitHub), and the diff from the base to the head.
- On the machine of the project's first work folder: a git worktree of that folder's checkout,
  `cases-PROJECT` beside the project's worktrees, which the daemon keeps between cases and
  never removes. In it the daemon fetches the same refs, checks out each case's head and base,
  and runs the project's `case_test` command at both, with `TEMET_WORK_CASE_TESTS` holding the
  case's test paths. The command runs as the person's user, with the daemon's environment, and
  may build and run anything the repository's tests do. A run's last 30 lines, at most 4 KiB
  each, are kept.

The database keeps two tables for them. `temet_work.case_projects` holds each such project
(`project`) and its build's state as JSON (`body`: how many builds were asked for, when it was
last listed), with the batch columns `updated_at`, `position` and `seq`.
`temet_work.cases` holds one row per case (`project`, `key`): `body`, the case as JSON (its
side, the pull request's number and ref, the head, merge, base and start-base commits, its
test paths, the test command, both runs' outcomes and last lines, whether and why it was
refused, the build slot it holds, its tries and its set version); `diff`, the merged diff,
at most 16 MB; `text`, the issue's text at its start or at the merge, unless the daemon
already keeps it among the step texts, which `body` then names by its key; and the same batch
columns. The rows stay until the database is removed; nothing prunes them. Case events
(`CasesAsked`, `CasesListed`, `CaseFound`, `CaseRefused`, `CaseText`, `CaseRan`) go in the
events table on the project's stream and hold no diff and no text.

A person reads them with `temet-work cases`, and an analyst reads the working set's
cases the same way, so a working-set case it reads, its text and diff among it, goes to its
model's provider. No case is in the view, a `watch` line, a record, a text, `timeline` (which
prints an event's kind and not its body), the MCP server or the `temet_work_read` views, and
no agent's brief or message holds one. A request that names an agent other than an analyst,
carries such an agent's secret or carries no person token is refused both commands; an
analyst is refused `cases build`, `--holdout` and every holdout case.

### Analyses and offerings

While a group that does `analyse` has an `analyst_budget` above 0 (`docs/commands.md`, "The
analyst and its offerings"), the daemon that decides the global stream reads the trends once
a day. It folds the stored log into step scores in memory, as `scores` does, and logs one
`TrendsRead` event: when it read, the main score it read, and for each score group its key
(`STAGE|BRIEF|AGENT`: a stage, a brief key and `runtime/model/effort`), its stage, its step
counts and means over the last 30 and the last 7 days, the 95% interval of the 30 days before
those 7, and whether it fell. It holds no issue id. These events stay in the events table until
the database is removed; nothing prunes them. The latest read is also kept in `facts` (kind
`trends`, replaced by each read), and each score group that fell and has not recovered (kind
`fall`, keyed by the score group, with when the fall was read and whether an analysis started
on it), deleted once a read finds it back inside its interval.

Each analysis is logged as events in the global stream (`AnalysisStarted`, `Analysed`,
`AnalysisEnded`): its group, its analyst, what started it, its score group, when it started
and ended, and how it ended, with the cents it had cost when its budget stopped it. `facts`
keeps each group's last analysis (kind `analysis`, keyed by the group), which the next one
replaces. The analyst is an agent like any other: its brief, with the score group's figures,
goes to its model's provider, and so does everything it reads (above).

Each offering is logged as events in the global stream (`Offered`, `OfferingReplayStarted`,
`OfferingCheckStarted`, `OfferingChecked` (each conflict the check found in a sentence that
quotes up to 100 characters of instruction text from each side, and the stages it could not
read), `OfferingReplayed`, `OfferingHoldoutReplayed`, `OfferingReplayLost`, `OfferingJudged`,
`OfferingSettled`, `OfferingLessonSent`, `OfferingLessonFailed`, `OfferingOverturned`) and kept
in `facts` (kind `offering`, keyed by its number). They hold its project, role, group, analyst
and score group; the pattern the analyst named; its change whole: each piece's place, path,
action and text, a runtime, model or effort, a code change's title and text, a lesson's kind
and text; the working-set cases it expects to fix and break; each replay's set, try and why it
was lost; the working set's report on the stage's first measure, with each named case's key
and its mean score in each arm; the holdout's report, its difference, interval, both arms'
costs and whether a canary passed, with no case in it; each gate step with why; each person's
overturn with its reason; its experiment's number, the issue a code change was filed as, and
mike's id for its lesson. Nothing deletes an offering. It goes to whoever runs `temet-work
offerings` (above). A code change's title and text go to the tracker as a filed issue, and a
lesson's text, the project's checkout path and the analyst's session id go to mike ("Where it
sends data").

Each replay of an offering is a person's `temet-work replay` (below) that the daemon deciding
the global stream runs as a child process on its own machine, as the person's user and with
the person token, asked for by `gate:offering-N` and within the project's `replay_budget`. It
reads, keeps and sends what a person's replay does. Its variant file is written under
`offering-replays/` while it runs (below, "Files it writes"), and its report is read back from
its standard output into the offering's events; nothing else of it is kept. A pieces offering
that goes live is run by its experiment's agents from the offering's facts, as the corpus
variant `offering-N`.

### Replays

A person's `temet-work replay` (`docs/commands.md`, "Replaying a stage") reads, keeps and
sends the following, only while `replay_budget` is above 0:

- From the live daemon, with the person token: the project's eval cases with their diff,
  text, plan, review points, rulings and notes; its recorded steps; the brief texts they
  name; and the texts of the config files each case's original step loaded. None of it is
  written to disk, except each session's brief and task, which its program is started
  with, and those config files, which are written into the session's config folder.
- On the database server `--database` names, a database of its own,
  `temet_work_replay_HOST_PID_MS`, which its daemon keeps its events in while it runs. The
  replay holds one connection to it, and drops it when it ends. A replay that was killed
  leaves it; the next replay on the machine drops it, as it does any replay database older
  than 7 days.
- Under `~/.local/state/temet-work/replays/`: `lock`, with the running replay's pid; the
  scratch folder `PID-MS`, with its daemon's machine file, config folder, person token, log,
  `daemon.pid`, `database-name`, the ids of the terminals it started, and the local project
  (`issues.json` with each case issue's key and text, an empty `repo.git`, and
  `writes.jsonl`, each write its daemon was refused); and `run/`, the run folder of the
  session that runs, a clone of the project's checkout at the commit it starts from, with
  its config folder and its result file. The run folder is removed after each run, and the
  scratch folder when the replay ends. The replay's socket is
  `$XDG_RUNTIME_DIR/temet-work/replay-PID-MS.sock`.
- The fetch of each case's start commit, from the project's checkout.
- One `~/.claude.json` trust entry for the run folder, written in the session's own config
  folder.
- The sessions under test send to their model's provider like any agent. Nothing goes to a
  code host or a tracker: the replay's daemon runs against the `local` service, which refuses
  every write.
- The report goes to standard output and is not kept.

Claude Code's status line also keeps each session's running cost,
`sessions/claude-SESSION.json` with `{"cost_usd": N}` under `~/.local/state/temet-work/`,
replacing it as it changes. A file unchanged for 30 days is removed when the next session's
file is first written. Claude's usage reading, and with it an ended agent's last reading
(`AgentUsed`), now carries that cost.

`start_step` keeps the `agent` and `base` a client sends (`docs/commands.md`, "An issue's
steps"), with `base_given` when the client gave the base.

### Issue stage settings

For up to 60 seconds after a fresh start, the runner reads the terminal screen
at most once per second until it sees an empty input box. It skips busy and
blocked terminals. It uses the same screen and Enter checks after the first
paste as for a message.

For a named project agent that Claude Code can load, the runner checks the work
folder and, if needed, the checkout on the same machine. The check returns the
frontmatter name and which folder supplied it. The terminal arguments expose
that name and, for a checkout copy, the checkout path. Claude Code gets access
to the added directory through `--add-dir`.

The daemon keeps a person's issue-level brief text, capped at 4,096 UTF-8 bytes, in
`SettingSet` events and the issue's settings. It adds the text to that issue role's next
launch brief sent to its runtime. Setting reads and the followed issue detail include
the text with runtime, model, effort and their sources. Project issue lines, notices
and the public status page omit it.

The detail sent to a client following an issue includes the complete editable stage
definitions and brief text, the source of the list, stage identities, planner
ownership, the workflow revision and the run and stop controls. With no saved list
it includes project or built-in definitions. This editor data excludes the contents
of role files and stays out of project summaries, issue lines and the general view.

The desktop editor sends the whole list with its revision and controls in an
authenticated `SetWorkflow`. A stage edit saves a person-owned workflow. Explicit
role settings remain separate. A selection or 700 ms typing pause sends one write,
with at most one in flight per issue. On refusal the app requests one fresh issue
detail and holds the unsent fields in memory without retrying the write.
Opening a previous-brief comparison reads the stored text by its content key once.

## Database selection

`temet-work database start` and `use` save a PostgreSQL URL, including any password, in `$XDG_CONFIG_HOME/temet-work/database` (default `~/.config/temet-work/database`, mode 0600). Only `use` replaces a selection. Its URL can appear in process arguments and shell history. The CLI connects directly to the selected server to authenticate and run `SELECT 1`. Status reports the database name, endpoint and reachability. It sends no selection to a running daemon.

For a local server, `start` calls Docker or Podman. The engine may fetch the pinned image from Docker Hub. The container publishes PostgreSQL on loopback and keeps the database in the named volume `NAME-data`. The engine receives the administrator password in the container environment. Anyone with engine access can inspect it and access the data. The CLI keeps the two role passwords in `postgres/NAME/temet_work` and `postgres/NAME/temet_work_read` beside the selection, each mode 0600, and sends them through the engine on standard input to PostgreSQL during setup. Keep these files with the volume.

## Local readiness checks

Each invocation of `temet-work check` runs these checks on the calling machine.
It reads the selected machine file and fetches project files using the checkout's
Git credentials. It starts configured extensions. It saves no readiness results.

- It sends `hello` and `server.status` to the local herdr-core socket or runs the
  tmux version command. It starts no terminal and opens no event subscription.
- If a project uses GitHub as its host or its project file names the GitHub tracker,
  the CLI reads the first nonempty value of `GITHUB_TOKEN` and `GH_TOKEN`. With a
  token it sends one authenticated `GET /user` to the GitHub API selected by
  `GH_HOST` (default `api.github.com`). It discards the identity and prints only
  the outcome. It follows no redirects and sends no request without a token.
- For configured agent runtimes it runs `claude auth status --json` or
  `codex login status` once each when applicable, using the shell's environment.
  These commands may write their own status files. The adapters also read local
  plugin information on success. The CLI omits plugin names and raw status output.
- It reads the configured database reference or the default selection, connects to PostgreSQL
  and reads the migration ledger's existence, versions and checksums. It prints
  no address or password and makes no database changes.

## Stage sessions and readiness

Before a start or resume the daemon sends the selected machine the launch
settings, names and rules. The machine reads its local runtime configuration
and opens a TCP connection to the provider or proxy. This sends no model
request. For each named MCP server it starts the configured local command or
contacts the configured HTTP or SSE URL with its configured headers. It
sends the MCP initialization, initialized notification and tool list request.
It invokes no tools. Before writing Claude's strict file or probing HTTP
and SSE servers, the check replaces references to protected credentials
such as `HTTPS_PROXY`, `ANTHROPIC_AUTH_TOKEN` and `NPM_TOKEN` with empty
strings, even when the reference gives a fallback. The proxy still routes
requests. Other variables such as `API_KEY` can supply a server credential.
The server and proxy can log the connection. Waits show the host and port
or the server name. They omit URL credentials, paths, headers and replies.

A Claude stage with a session table gets a private directory under
`/tmp/temet-work-session-<uuid>` on that machine. Its `mcp.json` contains only
the chosen entries, which can include command arguments, environment values,
URLs and secrets. `settings.json` holds the launch permissions, sandbox,
plugin and skill settings and hooks. `ask-kit/config.json`, when present,
holds the filtered domains, aliases and other ask-kit settings.
`rules.json` holds any refusal rules. The directory is created with mode
0700 and files with mode 0600. The runner requests removal after a failed
or cancelled check or when the agent ends. An interruption or failed
cleanup can leave a directory behind. Once the agent has stopped, the
account owner can remove it. A stage without a table creates none of these
files.

The pre-tool hook matches arguments locally. Only a denial sends an
authenticated count report. The report carries no tool name, arguments,
rule or reason. Each accepted report adds an event to the agent's history
and one refusal to its step. These survive replay and have the same
retention as the agent history. If the report cannot reach the daemon the
hook gives a diagnostic and the call stays denied. Its count can be lost.

## Connection checks in the desktop app

When the desktop app can't read a daemon's summary, it sends `watch` to the same socket and
receives the whole view on each change. When the daemon's data differs from what the app
knows, the app also sends `{"ask":"build"}` there and reads the build id.

On every connection the app first sends `{"ask":"run"}`. The daemon answers with a random id
that it makes when it starts, keeps only in memory and derives from nothing on the machine. The
app holds the id in memory while the window is open.

The app writes two files. `~/.local/state/temet-work/app-window.json` holds where its window was,
the screen's id, and the widths and heights you dragged its parts to, with mode 0600. It holds
nothing about your projects, the daemon is sent none of it, and the app writes it half a second
after you stop moving or sizing something. In the sandbox it neither reads nor writes it.

The other is `~/.config/temet-work/app-daemons.json`, written only when you press
**Add** or the remove button in its Daemons dialog: the name and the socket path of each daemon
you added, with mode 0600. It reads the file when it starts and when you use the dialog. To
tell two paths to one socket from two sockets, it follows the links in them without connecting.
It looks for no daemon by itself, and connects to one you added only when you press **Open**,
for as long as that window is open. The app sends your person token to that daemon with each
request you make in its window, as it does to your own daemon, and only when the socket belongs
to the user the token belongs to. In the sandbox it neither reads nor writes the file.

The app keeps the rest on your machine and stores none of it:

| When | What it reads or runs |
|---|---|
| The daemon's build is known and is another than the app's | `temet-work-app --build`, for the app at the path this one was started from and the one in `~/.local/bin` |
| You press **Check setup** | `temet-workd --version`, `temet-work --version` and `systemctl --user show` for the daemon's units. It checks that `~/.config/temet-work/config.toml` can be opened and looks in it for `[store]`, whether `~/.config/temet-work/database` exists, without opening it, and the last line of `~/.local/state/temet-work/starts` |
| You press **Start daemon** | `systemctl --user start` for the daemon's two units, then the new lines of `starts`, for the reason of a failed start |
| You press **Open the installed app** | That app, with this one's arguments and environment and `TEMET_WORK_APP_OPENED=1`. It prints `board shown` to the first app once it has a board |
| You press **Copy** | It puts the command shown, or the problem whose details are open, on the clipboard |

The app runs none of these programs with a socket you named in `TEMET_WORK_SOCKET`, with
`TEMET_WORK_DAEMON` set, for an agent, or in the sandbox. There it still runs the app at the path
it was started from with `--build` when that file changes.

## Warm sessions

A project whose `warm` setting is true has one warm session for each session stage on Claude
Code. The setting is off by default, and only a person changes it.

A warm session runs in the project's readers' folder and reads files there, such as `README.md`,
`AGENTS.md`, `.temet/flow.toml` and the documents they name. Claude Code sends what it reads to
the model provider, on the sign-in the stage's agents use. Each agent that starts as a fork sends
the same text again with its own requests.

The daemon starts it with a fixed prompt that names no issue. Its program gets no agent id, no
agent secret, no person token, no address of the daemon and no GitHub token. It runs with
`--safe-mode`, `--strict-mcp-config`, `--permission-mode dontAsk` and only the tools `Read`,
`Glob` and `Grep`, so it runs no command, changes no file and calls no MCP server. A read outside
its folder is refused unless a permission rule of yours allows it.

Claude Code keeps the session's transcript under its own `projects` folder, as for any session.
A fork copies the transcript into its own. temet-work deletes neither. temet-work reads a fork's
token counts from its transcript and leaves out the lines from before the agent started.

The database keeps the latest warm session of each stage in `facts`, under the kind `warm`: the
project and stage, machine, runtime, runner, model, effort, the account's name and folder, the
session's id and folder, its terminal's id, when it started, how far it is, a revision, whether a
person asked for a new one, and a SHA-256 digest of the project's repository names, clone
address, checkout path and stage file. Why one failed is kept as at most 256 characters of the
runner's words with recognized credentials replaced. The row goes with the project.

`WarmAsked` records a person's `warm` command with the project and stage. `WarmChanged` records
the same fields as the row. `SessionForked` and `SessionNotForked` record on the issue which
agent forked which session, or why it could not, and the agent's row keeps the id as
`forked_from`. These events stay with the log.

When an agent could not fork a session, `facts` also keeps, under the kind `fork_failures` and
the issue's id, the session's id, the reason as above and the time. A daemon that was stopped
then reads it at its next start and leaves the session unused. The issue's daemon removes the
row once the stage has a newer warm session. The row of an issue that is done can stay.

The view, `status` and the project summary carry each stage's state, the time it goes cold, why
it failed and its version. They leave out the session's id, folder, terminal and account.
A stop that fails is listed under Problems and on standard error with the session's id.

## Where it writes files

| Where | What | Moved by |
|---|---|---|
| `~/.config/temet-work/` | `config.toml`, which temet-work reads at start and again each time it is saved. The daemon writes it too, and only after a person's `temet-work project`, `group` or `agent` command (or the desktop app's Manage view), and at start when it was given its database and no file: it edits the text it last applied, keeping your comments, or writes the projects, areas, agents and groups its database holds. Nothing new is stored or sent: those are the entries the database already holds | `XDG_CONFIG_HOME`, or `temet-workd --config FILE` |
| `~/.config/temet-work/tls.crt` and `tls.key` | `temet-work token --tls` writes the self-signed certificate and private key with mode 0600. It prints their paths and the SHA-256 fingerprint. `--tls --new` replaces both. The daemon reads the files named by `listen` at startup and for each TLS connection. A private key open to other users is refused. | `XDG_CONFIG_HOME` |
| `~/.config/temet-work/tls-fingerprint` | The client reads the expected SHA-256 certificate fingerprint from this file when the `tcps://` address omits `?sha256=HEX`. Copy the fingerprint from the daemon's machine. | `XDG_CONFIG_HOME` |
| `~/.config/temet-work/token` | The token a client presents to reach the daemon over TCP: 256 random bits as 64 hex digits, written by `temet-work token` with mode 0600, and replaced only by `temet-work token --new`. The daemon reads it when it starts with `listen` set and again for each TCP connection, and compares SHA-256 digests; it does not log it, print it or put it in the view or `events.jsonl`. A client reads it, or `TEMET_WORK_TOKEN`, and sends it as the first line of each TCP connection. A file others than its user can read or change is refused by both, naming the file. Copy it to each client machine's own token file yourself | `XDG_CONFIG_HOME` |
| `~/.config/temet-work/web-token` | The status page's token: 256 random bits as hex, readable by you alone, written by `temet-work web-token` and read by the daemon at start when `web` is set and again for each request to the page. The daemon does not start the page when the file is missing or others can read it, and refuses every request while it is | `XDG_CONFIG_HOME` |
| `~/.config/temet-work/app-daemons.json` | The daemons you added in the desktop app, each by its name and socket path, mode 0600. Only the app writes it, when you add or remove one, and only the app reads it. | `XDG_CONFIG_HOME` |
| `~/.local/state/temet-work/app-window.json` | Where the desktop app's window was, its screen's id and the sizes you gave its parts, mode 0600. Only the app writes and reads it. Deleting it gives the window its own place and sizes again. | `XDG_STATE_HOME` |
| `~/.config/temet-work/person-token` | The person token: 256 random bits as 64 hex digits, mode 0600, made by the daemon when it starts and the file is missing, or by `temet-work token --person`, and replaced only by `temet-work token --person --new`. The daemon reads it again for each request that changes something and carries a person token, and the command line on a person's terminal and the desktop app read it for each command they send; each compares or sends it and keeps no copy. A file others than its user may read or change is refused | `XDG_CONFIG_HOME` |
| `~/.config/temet-work/webhook-secrets/OWNER/NAME` | Each repository's webhook secret, which you write and temet-work reads for each delivery on its channel, to check its `X-Hub-Signature-256`. temet-work does not write it, log it, send it or put it in the view or `events.jsonl`. A file others than its owner may read is refused | `XDG_CONFIG_HOME` |
| The PostgreSQL database selected at daemon startup (`docs/configuration.md`, "The database"), in the schema `temet_work` | Every event the daemon records, the ones the next row lists, each with its time, its stream (its issue, its project, or `global`), its number in that stream, its kind and the transaction that wrote it; each ended agent's last reading (`AgentUsed`: its total tokens and its cost in cents, where its runtime reported one), which stays until deleted and is not pruned with agent state changes, and is kept in the agent's object with the figures the agent added over the session it carried on, if it carried one on; the objects those events made: issues, each with the time its first agent started and the count of its review verdicts and arbiter rulings by outcome (what came of them once the issue settled it: merged, sent back, borne out, overruled, kept or overturned) per role and per `[[agent]]` id, plans, each with the shell command of its bug test when it names one, review rounds, each with its outcome and the `[[agent]]` id its reviewer ran as (none when a setting made the agent run something else) and what the round's change did to its tests (the next sentence), agents, decisions, each ruling with its outcome and the `[[agent]]` id its arbiter ran as (counts start with the first build that keeps them: rounds and rulings recorded before it have none, and an older daemon that holds an issue writes it again without them), and each experiment's outcome as a decision of the kind `experiment`, rules, experiments (below), folders, groups, projects, writes and settings; each `Landed` (the project, the commit it reports up to, and for each commit its id, committer time, whether it is on the default branch's first-parent line, its pull request's number, the issue numbers that pull request closes and the commits it reverts), and in each project's `project_file` fact the commit landed commits were reported up to; and each claim a daemon holds on a stream: the daemon's id (its machine's name, which is `daemon_host` or else the machine's host name when the daemon first starts), its epoch and until when it holds it. What each machine's file lists is kept under that name (`MachineListed`, and a `machine_listing` fact): its projects with their repositories, its work folders and checkouts with their whole paths, its areas, groups with their agents, routes (each with its priority, the roles, projects, areas, stages, reviewers and machines it is for, and its agents with their runtimes, models and efforts), limits with the runtimes each machine may start, accounts with their config folders, variants with their text, personal schedules and settings, as the file gives them, and when the machine was first listed. The name is also on the machine's folders, agents, steps, slots and disk limits, in `LocalNamed` for the machine older rows call `local`, and, with each issue more than one machine can work, as the machine it is worked from (`IssueHomed`). `FolderKept` names the machine whose file lists a checkout on another machine. Every daemon and every person who can read the database sees them. Each issue in review keeps, while a commit pushed to one of its pull requests during the review has not yet been told to its reviewer, the head commit the reviewer last heard of in each repository such a commit went to, and the count of events applied when a head last changed in review. Each issue in review, and each review round's record, keeps what the round's change did to its tests (`PullRequestReady`, `BugTestRan`): the repository, path and name of each test it removes or skips and the trimmed line of each assertion it removes (each at most 200 characters), the merge base and head commits, and for the plan's bug test the command, the commits it ran at, whether it passed or failed at each, and the last 30 lines of its output at each, at most 4 KB per run, or why it did not run. Each event also names the daemon that committed it, and every daemon on the database reads every event. The 512 answers GitHub's API gave the tracker, the code host and the mirror that were used most recently, with their ETags (the open issues of each project with their texts, milestones, pull requests and their checks), are kept in `facts` as they change and dropped as newer ones push them out of the store, or as the head whose check runs they are moves, so that a daemon starting again, or taking a project over, asks GitHub with them and is answered from them when nothing changed. Each daemon also keeps in `facts`, under its name, where its reader of the other daemons' events stood at its last commit (a transaction number and a position), so that when it starts again it applies the issue syncs committed since. They stay until deleted, with two exceptions, which the daemon deletes once a day: the state changes of each agent whose issue is done and last changed more than `keep_agent_changes` days ago, and each write an outside client asked for that finished more than `keep_writes` days ago (30 days each unless set, `docs/settings.md`). Pruning removes finished write objects from the objects table, while the `WriteAsked`, `WriteDone` and `WriteFailed` events stay in the event log — including the base64-encoded image bytes carried inside `WriteAsked`. The agent itself and the issue stay too. The server's `pg_stat_statements` counts each statement's calls and time, and the daemon keeps an hour of samples of those counts in memory for `temet-work status`, which shows the ten statements that took most time, with their text, and the round trip to the database | The address in `~/.config/temet-work/database`, or in the variable or the file that an override or `[store] database` names. The daemon reads it at start and with `migrate`, `import` and `verify`, and does not write it or print it |
| `~/.local/state/temet-work/` | `events.jsonl`, the event log daemons kept before the database: `temet-workd import` reads it once to move it into the database and writes nothing to it, and the daemon no longer writes it. It holds the issues, plans, review points, rulings, the choices agents record (the question, the options, the one taken, why, the cost to undo, the point and the agent that chose), a person's overturn reasons and the rules made from them, each rule's trial when a person put it on one (`RuleTrialStarted`: its group, how many issues it takes, its measure and the ids of the issues it is measured against) and its end (`RuleTrialEnded`: the ids of the trial's issues, how many decisions were overturned and how many review rounds there were on each side, and whether the rule was kept), and each person's refine: the issue, the title written to its tracker when it changed, the person's checks when given, and whether it was sent to a refiner. It holds each write an outside client sent with `write` (`WriteAsked`): its id, the repository, and the write: a new issue's title, text, labels and milestone, an issue's labels or milestone, the pull request to merge with its method and head, a repository label's action, name, id, new name and colour, a milestone's or issue's edited fields, or an image's base64 bytes (up to 10 MiB decoded), extension and alt text; then what the write made (`WriteDone`: the issue's number and address, the labels or milestone set, the merge commit, the confirmed label, milestone or issue edit fields, or the image's branch, path, URL and Markdown without its bytes) or why it failed (`WriteFailed`: GitHub's message and status). Plan checks, a person's checks, review points, the author's replies, rulings, choices and overturn reasons are stored with every control character dropped but the line feed and the tab, and with each other line break (a carriage return, NEL, U+2028 and U+2029) stored as a line feed. It also holds the text `gh` or `glab` returns when it refuses a merge, each pull request's branch as its code host reports it (logged the first time a read finds it and again when it changes), the commit at the head of each pull request as its code host reports it (`PullHead`, logged in the same way, so that a commit pushed while a person is to merge the pull request is found even after a restart), the repository and number of each pull request a person closed without merging, as a read in review or the merge found it, the SHA-256 digest of each agent's secret, the line an agent's turn ended on when it ended in an error, with the reset time that line gives; whether an agent that ended had lost its program, as to a reboot; each investigation: its group, investigator and start time, each issue it filed (its id, title and milestone, and each link to an issue it waits for that its tracker did not make, with the tracker's reason), and its end time with how many issues it filed; each link temet-work made in a tracker (`DependencyLinked`: the issue, the issue it waits for and when it was linked); the runtime and model each agent was started with, and the session id each Claude Code or Gemini CLI agent was started with (`--session-id`, a random UUID), so a Claude Code agent's transcript is found again after a restart; the session id a Codex agent's rollout gives, once its reader finds it (`SessionFound`); each agent started in place of one whose program was lost that carries on that agent's session (`SessionResumed`, with the agent, the lost agent and the session id), or that started fresh instead (`SessionNotResumed`, with the agent, the lost agent and the reason, which can name the transcript's path); each agent whose terminal did not start (`AgentNotStarted`, with the agent's id and the runner's reason); the author's reply to each point of a review block, sent with the first ready after it; each plan check's state as the loop learned it: waiting in the plan, and in each verdict the checks the reviewer found do not hold (the others passed), with running and the return to waiting following from the author's ready and a change sent back; and in each verdict the points of the round before that it kept open (the others resolved); each milestone its tracker lists as open, with its due date, logged when it is first listed, when its due date changes and when the tracker stops listing it; each ruling's and each choice's cost to undo and its point; each time a person held or resumed the daemon; each move a person made with `temet-work move`: the issue and the stage it was moved to; each agent a person assigned to an issue, with that issue and the issue it came from, and each agent a person unassigned, with the issue it was taken off; and when the brief a moved agent was sent reached it. Each entry has the time it was logged, from which the daemon works out when each issue last changed and when each agent's state last changed. It holds no reading of an agent's context or usage, except that when a review round blocks while the issue's author holds at least `fresh_at` tokens of context and the author is replaced by a fresh one, it holds the issue, the author and those tokens (`AuthorRenewed`). It holds no step up an author's escalation ladder: the daemon takes those steps again from the reviews, checks and rulings when it replays the log. The web addresses are not in it: the daemon makes them again from the configuration and its environment. It also holds each project, work folder and group the configuration adds or changes, as the file gives them (a group with the agent each of its roles runs and the agents each escalates to), and each one it no longer lists (`ProjectRemoved`, `FolderRemoved`, `GroupRemoved`, with the id alone), and each worktree removed from disk once its folder left (`WorktreeRemoved`, with the folder's id), each removal given up because no checkout on its machine is configured any more (`WorktreeLeft`, with the folder's id), and each main folder's switch back to its default branch that ran after its issue finished (`SwitchBackFinished`, with the machine's name and the folder's path), and whether each work folder's checkout is cloned by the daemon when it is missing, as the machine file gives `folders_in` (`FolderClones`, with the folder's id and true or false). It also holds each time a person stopped an agent (`AgentStoppedByPerson`, with the agent's id) or started an issue again (`IssueStartedByPerson`, with the issue's id), and each time a project's webhook channel connected, was lost or was no longer followed (`ChannelChanged`). Older `MachineSet` entries give the machine's name and `slots`, read as its session limit. It holds each `[[account]]` the machine file declares, as it changes (`AccountSet`, with its id, runtime, machine and config folder, and `AccountRemoved`), and for each agent started under one, that account's id and folder (`AgentAccount`, logged with its `AgentStarted`). It holds no sign-in, token or file from an account's folder. Each time the head of a project's default branch moves, it holds that commit's id with the whole text of the project's `.temet-work/config.toml` there, or that it has none, and the whole text of each brief file the file names that is at that commit, by its path (`ProjectFileRead`), so the log holds every version of them the daemon read. The channel's address is a setting, so it is in `events.jsonl` as `config.toml` or a person's `set` gave it. A log written while temet-work still deployed what merged also holds each project's deploy and verify commands and the output of each verify command; the daemon reads past them and writes no more. `deploy-handoff` and `deploy-handoff.stale`, files an older build kept beside the log, are no longer read or written | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `machine` beside the event log (`~/.local/state/temet-work/machine`) | This machine's name in the database: `daemon_host`, or else the machine's host name, written when the daemon first starts on a database and read at each start after | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `copies/` beside the event log (`~/.local/state/temet-work/copies/`) | One bare git copy of each repository that `change`, `show`, `search` or `code` has read, and of each project's repository whose code host is in the build, for its own file and the check of a `ready`, under the code host's id and the repository's name (`copies/github/ankh-morpork/watch.git`): every commit and file of its branches, and the heads of the pull requests, the default branch and the last branch compared, under `refs/temet-work/`. Function indexes stay in memory and disappear when the daemon stops. It has no working tree and no build folder. Readers of one repository share its one copy, and a later read fetches into it. Delete the folder to remove the copies; the next read clones again | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `readers` in the worktrees folder of the project's checkout on a machine (`<checkout>/.claude/worktrees/readers`, or under the `worktrees` the project's stage file sets), and `readers/` beside the event log (`~/.local/state/temet-work/readers/`) | One folder per project and machine that its refiners, reviewers, arbiters and investigators run in, made before such an agent starts, on its machine. On a machine with a checkout of the project it is `readers` in the checkout's worktrees folder, a detached git worktree of that checkout, listed among the checkout's worktrees, with the worktrees folder added to the checkout's `.git/info/exclude` so the person's checkout stays clean: before each such agent starts it is made when missing, fetched, put at the head of the default branch with nothing uncommitted, and given the ignored instruction files of the checkout (the next row). While another reader of the project runs there the refresh removes nothing and leaves a plain folder as it stands, and a refresh that fails leaves the folder as it is. When the configuration lists no folder in that checkout on that machine any more, it is removed with `git worktree remove --force` and `git worktree prune` once no reader runs there. A plain folder found at that path is removed first. The folder `readers/PROJECT` beside the event log, where earlier builds kept it (`readers/watch`), is removed the same way by the first reader of the project to start with no other reader running on a machine with a checkout. Where the machine has no checkout it is an empty folder, which temet-work writes nothing in and never empties. No author is given it. A group's analyst runs in `readers/analyst-GROUP` instead, an empty folder made before it starts that is never a checkout | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| The git folder of each worktree temet-work makes, an author's or the readers', on its machine (`.git/worktrees/NAME` in the checkout) | `temet-work-instructions`, the paths of the instruction files last copied into the worktree from its checkout, so the next copy removes the ones the checkout no longer has, and `temet-work-tracked`, the instruction files git tracks in either, written during the copy and removed after it. The copied files themselves are in the worktree: the checkout's `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` and files under `.claude/rules`, `.claude/agents`, `.claude/skills` and `.claude/commands` that git ignores in the worktree and neither folder tracks, with their text as it is in the checkout | Not moved |
| An issue's worktree in its project's checkout, on the checkout's machine (`.claude/worktrees/issue-N` in the checkout, or the `worktrees` folder and `branch` of the project's `.temet/flow.toml`) | A git worktree on the open pull request's same-repository branch, a linked branch or the issue branch, made when the issue's author is placed. After release and the last agent leaves, Git removes a clean worktree. Modified or untracked files keep the worktree on disk. temet-work adds the worktrees folder to the checkout's `.git/info/exclude`, so `git status` there does not show it. The daemon's record of each work folder also holds the path of its holder's worktree until removal or release with `WorktreeLeft` | Not moved |
| `variants/` beside the event log (`~/.local/state/temet-work/variants/`), made with mode 0700, on the machine each agent runs on | For each agent that runs a corpus variant with config or work pieces, a config folder of its own (`variants/AGENT`): links to the entries of the login folder, and real copies of `settings.json` and `.claude.json` (Claude Code) or `config.toml` (Codex), with the variant's text written in. `.claude.json` names the login's account but holds no credential; Claude Code's `.credentials.json` is never copied, and Codex's `auth.json` is a link. Folders whose newest change is over 30 days old are removed when the next one is built. The login folder is changed in one way only: a `projects` or `sessions` folder it lacks is made there, empty. A session of Claude Code under a variant gets `CLAUDE_SECURESTORAGE_CONFIG_DIR` in its environment, naming the login folder; its build runs `claude auth status --json` or `codex login status` once in the new folder, which writes its own files there. The variant's text is also in the database, as events and facts, and is sent in the build program's environment through herdr-core's `machine.exec` | `XDG_STATE_HOME` |
| `offering-replays/` under `~/.local/state/temet-work/`, on the machine of the daemon that decides the global stream | One file per running replay of an offering, `PID-MS.toml`: the offering's change as the replay's variant file (each piece's place, path, action and text, or a model and effort). It is removed when the replay ends | `XDG_STATE_HOME` |
| `FILE.prompts/` beside the daemon's log path `FILE`, mode 0700 | Each fresh built-in session has one mode-0600 file containing its full first prompt. Its name uses the digest of the agent secret. The runner on the daemon machine unlinks it before reading and sending the text, including for remote terminals. Failed or cancelled starts discard the file. At startup the daemon removes abandoned files whose locks are free. The launch arguments and environment omit the first brief. A resume still carries its next message as an argument. | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `tmux/` beside the event log (`~/.local/state/temet-work/tmux/`), made with mode 0700 | One script per agent started on tmux, `SESSION.sh`, mode 0600: the agent's environment, its secret among them, and its program with its arguments. A fresh built-in session receives the first brief on the standard input of `tmux load-buffer` after its composer is ready. The session's `sh` removes the script as it reads it, so the script lasts from the start until the session's program begins; a start that fails removes it, and one left by a daemon that stopped in between is removed at its next first poll. With no event log, as for `temet-workd --once`, the folder is `temet-work-scripts` under `XDG_RUNTIME_DIR` when it is set, else under the system's temporary folder; a folder that is a symlink, or whose mode the daemon cannot set to 0700 because another user made it, fails the start and holds no script | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `folders_in/ID`, for a project or checkout the machine file gives as `folders_in`, on the checkout's machine | A clone of the project's repository, made when it is not there, and set up with the project's `setup`; it is made in `folders_in/.ID.cloning` and moved into place, and carries the empty file `.git/temet-work-setup` until its `setup` passes. temet-work then uses it as the checkout its worktrees are made from, and never removes it | The machine file's `folders_in` |
| The git dir of an issue's work folder, on the folder's machine, while the plan's bug test runs | `temet-work-bug-test`, a marker naming the branch or commit the folder was on, and `temet-work-bug-test.lock/pid`, the run's process id, both removed when the run ends; a marker left by a run that was killed is read by the next run, which puts the folder back first. The test's output goes to a file `temet-work-bug-test.XXXXXX` in `TMPDIR` (or `/tmp`), removed after it is read. The run checks out the merge base and the head in the folder and puts it back on its branch | Not moved |
| `starts` beside the event log (`~/.local/state/temet-work/starts`) | One line each time `temet-workd` starts as a daemon, with the time and the build id, one each time `scripts/install-daemon` installs a build, with the time, and one each time it stops with an error, with the time and the error's text on one line, cut to 300 characters; the text can name paths, the machine file and the database's migrations. The file is cut to its last 500 lines once it holds 1,000. `temet-work health` reads it on the same machine. `temet-work daemon-failed`, which systemd runs when it stops starting the daemon, posts the count of starts and the last error's line to the projects' `notify` addresses ("Where it sends data") | `XDG_STATE_HOME`, or `temet-workd --log FILE` |
| `$XDG_RUNTIME_DIR/temet-work/` | `daemon.sock`, the daemon's socket. It is in `~/.local/state/temet-work/` when `XDG_RUNTIME_DIR` is not set, as on a Mac | `TEMET_WORK_SOCKET` |
| Standard error | A line for each request that changes something, `request: by=AGENT COMMAND -> done`, and for each refused request, `-> refused: REASON`; none for a `status`, `view`, `issue`, `closed`, `screen`, `change`, `show`, `search`, `ci`, `settings` or `repo` request the daemon answers. Also a line per new problem, a line per agent started (`started: AGENT on MACHINE in FOLDER (terminal T)`), and before it, for a folder, `trusted: FOLDER on MACHINE, for AGENT` (`MACHINE` is `this machine` for the daemon's own); for an agent whose terminal did not start, `not started: AGENT on MACHINE: REASON`, or `not started: AGENT: cannot trust FOLDER on MACHINE: REASON`. Each check of an agent's input box around a send gives `input box: AGENT: WHAT`, such as `empty, sent`, `input box holds unsent text; held (2 of 3)` or `the sent text is still in the box, pressed Enter (1 of 2)`, with the runner's reason when a screen read or an Enter press failed; it holds none of the box's text. A work folder's preparation gives `prepared: FOLDER (PATH) for ISSUE` or `not prepared: FOLDER for ISSUE: REASON`, where the reason may hold the folder's path, the checkout's path, the code host's clone address of a checkout being cloned, the project's `setup` command and the last 5 lines a failed step printed; a main folder's switch back gives `switched back: PATH` or `not switched back: REASON`, and a worktree's removal `removed: the worktree PATH` or `not removed: REASON`. A webhook channel that drops or cannot be reached gives `webhook channel HOST: REASON; connecting again in N ms`, with the channel's host and not its address, and a delivery whose signature does not match gives `webhook channel: refused EVENT delivery ID for OWNER/NAME`, then `webhook channel: refused: REASON`; the event and the delivery id are printed only in GitHub's form (lower-case letters and `_`, at most 40; hex digits and `-`, at most 64), and as `(malformed)` otherwise. The reason that goes to Problems, `status` and the desktop app names the repository only. A stop of an ended agent's terminal that fails gives `cannot stop AGENT's terminal T: REASON; trying again in a minute`, once per try. While a stop after an agent's last reminder keeps failing, the runner's problem lists `cannot stop AGENT's terminal T: REASON`, with the reason from the latest try: it is sent in `status` and to the desktop app, and printed here once as a new problem (`problem: runner: …`), and again only when the runner's problem line changes. While a stop the loop asked for keeps failing, as after a merge or a close in the tracker, Problems lists `stop AGENT` with the reason the runner family gave the last time the loop asked for that stop: it is sent in `status` and to the desktop app, printed here as `problem: stop AGENT: REASON` when it first fails and again when that reason changes, and dropped once the agent has ended, whatever ended it. The loop asks each round for the stop of an agent whose step is over for good, so its line follows the latest try; any other line keeps its first reason. Such a stop is tried again once a minute, and the tries print no line of their own. Under systemd it goes to the journal | |
| `~/.claude.json`, Claude Code's user file, on the daemon's machine and on each other machine a work folder is on or an agent runs on | `projects.<folder>.hasTrustDialogAccepted` for each work folder on that machine, and for each readers' folder an agent has run in there, so a Claude Code agent does not stop at the folder-trust question. On another machine `temet-work trust-folder` writes it there. Nothing else in the file changes | `CLAUDE_CONFIG_DIR`; for an agent under an `[[account]]`, the account's folder |
| `config.toml` in Codex's folder (`~/.codex`, or the folder of a Codex `[[account]]`), on the machine a Codex agent's folder is on | `[projects."<root>"] trust_level = "trusted"` for each work folder and readers' folder a Codex agent has run in, so it does not stop at Codex's folder-trust question. `<root>` is the main checkout of the git repository the folder is in, the same entry Codex writes when a person answers that question, or the folder itself outside git; nothing is written when that entry or one for the folder is trusted already, or when the person marked either untrusted, which fails the agent's start naming the file. The file's comments and other keys stay | `CODEX_HOME`; for an agent under an `[[account]]`, the account's `folder` |

An `add_project` request sends the `no_group` choice to the daemon with the other onboarding
answers. The resulting machine file lists the project without adding it to a group.

## Removing it

Uninstall with `cargo uninstall temet-work`. Then delete `~/.config/temet-work/` and
`~/.local/state/temet-work/`, and drop the database's schema (`DROP SCHEMA temet_work CASCADE`)
or the database, to remove its data. The trust entries in `~/.claude.json` and in Codex's `config.toml`, on
each machine a work folder was on or an agent ran on, stay until you remove them, and so do the
readers' folders made on other machines, and each clone the daemon made at `folders_in/ID`. A checkout keeps a readers' worktree temet-work did not remove in its list of worktrees until `git worktree prune` runs there after the folder is gone. The agents it started run in herdr-core terminals labelled
`owner=temet-work`, and keep running until you stop them. Each herdr terminal also carries `herdr.space`,
`herdr.tab` and `herdr.name`, so the herdr app shows it in its group's space, in its issue's
tab, or for an investigator in a tab of its own. A herdr app that shows a terminal turns
herdr-core's `keep` on for it and adds a `where` label (`docs/findings/herdr-core.md`,
Labels). Agents started on tmux run in the daemon's own tmux server,
`tmux -L temet-work-XXXXXXXX`, until you stop it with `tmux -L temet-work-XXXXXXXX
kill-server`. Their sessions carry the start's labels, `owner` and `program`, and no `herdr.*`
label.

## Messages between agents

`temet-work tell` stores the message text, issue, sender id and role, recipient role,
and event order in `MessageSent`. Delivery records the recipient agent in
`MessageHeard`, or a reason in `MessageNotHeard`. The issue row keeps the same messages,
so replay and database reload preserve them. These events follow the existing log and
issue retention; delivery does not delete the text. `StoppedAfterReminders` records
that an agent exhausted its idle reminders, so its session is not resumed next round.

`ask` and `answer` use the same issue stream, outbox and retention as `tell`.
Each `MessageSent` contains the cleaned body (up to 8 KiB), original issue,
sender id and role, recipient role, transport number and peer question number.
The issue row links the messages and records delivery, who received them and
any failure or reason for closing without an answer. A reply can confirm receipt
before the hook does. Answering or closing a question keeps both messages.
If the runner reports a completed first turn on a message-only resume without
reporting its start, the daemon records the working and idle transitions from
the turn count. The count itself stays in the runner's memory.

The recipient gets the text through the runtime's tool hook, terminal input
or the first prompt of a resumed session. Its model provider can see the text.
The daemon sends no question or answer to the tracker. Anyone who can read
`questions ISSUE` through the daemon, CLI or MCP at `read` can page through
the full exchange and reasons. MCP writes require `act` and the sending agent's
credentials. The full view and followed issue detail expose the newest 20
questions with answers, sender and delivery metadata, reasons and the first
1,000 characters of each body. The project summary omits these exchanges.

An arbiter's ruling (`temet-work rule`) also writes one `MessageSent` from the arbiter to
each role with a running agent on the issue, holding the ruling's text, stored and
delivered like any other message.

`temet-work arbitrate` stores a question in `QuestionAsked`: its number, the asker's id and
role, the question text (at most 8 KiB), the options the asker gave, whether the daemon
raised it for an agent that stopped moving, and then the end of that agent's terminal screen
(its last reply, at most 4 KiB, control characters dropped), and the decision that ruled it.
The issue row keeps the question. The ruling (`temet-work rule --question`) is a decision of
the kind question ruling, with the ruling text as its reason, plus one `MessageSent` to the
asker's role. Both follow the event log and issue retention, and go to whoever reads the
issue's decisions or messages, and to the arbiter's brief.

An arbiter that ends while a refinement question is unanswered records the existing
`ended_waited_on` or `lost_waited_on` field on its agent row, for the start limit.

The daemon records `LoopRulesChanged` once, at its first start with this rule, and keeps a
flag saying it was applied with its counters. The review rounds an older log set for a
scope are kept with the counters too, as a scope and a number, so that log replays as it
did. A project file that still gives `[review] rounds` keeps one line per ignored key with
the file's state, shown under Problems; the value itself is not stored.

The daemon records `StageModelsKept` once in the same way, with a flag in its counters. The
event holds only its kind and the time. Send-backs logged before it replay under the older
rule for an author whose ladder ends, so the steps already kept on issues stay as they are.

An exhausted unreachable delivery or a delivery with an ambiguous result also writes
`MessageNotHeard`, including its attempt count and runner error. Delivery cooldowns
and paused input checks are held in memory; the message's failure survives a restart.

The runner sends a message to the recipient's terminal, or includes the oldest pending
message in the first prompt when resuming its session and queues the rest. A `tell`
is limited to 64 KiB. The recipient's model provider sees
that text through the runtime, as it sees the rest of the conversation. Messages are
not posted to the issue tracker. `temet-work issue` exposes them in full to its readers;
`status --json` and the watched view expose the first 1,000 characters, sender, destination,
delivery status and a truncation marker. Message text and delivery reasons may contain
file paths and other details the sender included. The MCP tools use the same commands
and authentication rules. Message-only resumes receive a new agent id and secret while
keeping the prior session id; the secret is never included in the message or view.

Store-follow, claim-renewal, statement-sampling and retention-prune failures now appear in Problems with their existing error text, consecutive failure count and next retry time. Their counters and deadlines stay in daemon memory and clear after recovery or restart. A failed follower reconnects from the last page already sent to the daemon; it does not persist an additional cursor.

Failed extension and tmux feed polls keep an in-memory failure count and retry deadline. Their Problems lines include the count and wait; polling failures back off up to one minute. Failed merge calls keep an in-memory per-issue count and next attempt, exposed under Problems, with waits up to thirty minutes. Success resets these counters; daemon restart clears them.

The runner keeps consecutive failure counts and retry deadlines in memory for terminal starts and stops, folder preparation, switch-back and removal. Problems exposes the operation, existing failure reason, count and next attempt time. These counters are not written to the event store and reset on daemon restart.

Periodic usage and disk read errors also back off from one minute to thirty minutes; failed sign-in checks back off from ten to thirty minutes. Each exposes its last error, consecutive count and next attempt time under Problems. A successful read restores the normal cadence. These retry counters stay in memory.

Tracker syncs and codehost pull-request, project-file and main-pipeline reads retain in-memory consecutive failure counts and retry deadlines. Repeated failures expose their count in Problems and delay further polling up to thirty minutes (or the configured healthy interval, when longer). Successful reads clear the error history. New deliveries, pushes and changed pull requests can prompt an earlier read.

The native issue timeline (`thread`) shows bounded previews of recorded notes, agent
messages and failure reasons, together with agent, machine and session references. Each
event detail is at most 600 characters, with control characters replaced by spaces.
Authentication digests and launch bodies are omitted. Reads use the existing history cache,
bounded to 4 MiB; local and followed commits invalidate affected issues and note searches,
including reads still in flight. Failed reads are returned as errors and are not cached.

A review round and its `ReviewFinished` event keep each repository's added and removed
line counts and changed-file count, the reviewer's elapsed milliseconds, and up to 100
opened paths of at most 200 characters each. Missing readings are stored as absent fields.
The round's test report keeps when the reviewer first received the round. The ready check
reads size from the code host's bare copy. At a verdict, the runner asks the runtime on the
reviewer's machine for files opened since the later of that round's delivery and the
session's start, with a ten-second execution limit. Claude reads `Read.file_path` and
`temet-work show PROJECT PATH` calls from the session transcript; show paths keep their
project prefix. File contents are not kept by this read. With no reviewer session the
opened paths and elapsed time are unread. These facts appear in the reviewer brief,
issue status and thread, and follow the existing retention of review events and rounds.

The stored review round also keeps each repository's pull request number and the full id of
its head commit when the verdict was taken. They follow the round's retention. A reviewer
asked again after it approved gets the approved commit and the commit there now in its
message, each by its first 12 characters, and the patch between them labelled with both full
ids. The message goes to its model provider, as its other messages do.

## Checking an author's work before a stop

The runner sends the worktree paths and any known pull request branch names to
the author's machine. The check uses local Git data and returns the current
commit ID, counts of uncommitted files and unpushed commits, and whether a merge
or rebase is in progress. The daemon keeps the pending stop in memory. The
request to commit and push names the issue, the affected projects, what remains
to be done and the time allowed. It includes no file names or contents.

## Preparing a branch for review

A ready event records the planned commands, stage names, timeouts, repositories
and issue branches. The runner sends the command, expected commit and worktree
path to the worktree's machine. It runs with the account and credentials on that
machine. A rebase fetches from the Git remote and can push a rewritten issue
branch. The remote sees the branch name and the commits it receives.

The issue and event log keep the old and new commits and the default branch
name and head. Reviewer briefs include up to 30 merged commit IDs and subjects,
up to 20 changed paths per commit and a count of omitted commits. A conflict
can put file names in the author's fix request. Each submitted check keeps
its command and commit for pass reuse.
A failed check keeps the last 30 lines of output, capped at 4 KiB, in the
event, a result note and the fix request. That output may contain anything the
command prints. The worktree's Git metadata holds the latest command log and
results keyed by the command and commit until the worktree is removed.

## Command stages before a merge

The daemon's machine, or the machine named by `on`, receives the command,
optional check, timeout, checkout and worktree paths, project and issue IDs,
stage name and commit. The shell can use that account's credentials.
Commands can send data to services they call.
The stage worktree and its Git metadata stay on the machine. The metadata
holds the latest output and a saved result for restart recovery.

The daemon records the step, machine, command definition and commit. The
result event and note keep the exit code and the last 40 lines of output,
up to 16 KiB. On failure the same tail can enter the revision request and
the next agent's brief, which goes to its model provider. A failure without
a revision target appears in Problems and can reach the configured notification
webhook. Avoid printing secrets in either command.

## Schedules

The daemon reads project schedules from the flow file and personal schedules
from its machine file. A personal schedule is shared with daemons following
that configuration. Its name, command, session instructions or issue template
can appear in saved events, snapshots and database backups. Keep credentials
out of those fields. Removing an entry stops new requests and leaves the
event history intact. A session a `[[route]]` gave its agent keeps the route's and the
agent's ids with the model and effort, beside the runtime, in the events and records of its
run. That agent's provider receives the session's instructions in place of the one the
schedule names. `temet-work schedule PROJECT add` writes one entry to the
machine file and changes nothing else in it.

Turning a schedule on or off with a command saves the project, the schedule's
name, the setting and how often it was set. Asking for a run saves a person as
its cause, without a name. Both are in the project's event log and queue, which
daemons sharing the database read.

The project view and its followers receive each schedule's name, source, timing,
kind of work, setting, version, next time, last run number with its time and
outcome, active run numbers, the waiting run's due time and reason, and the name
of the daemon that decides it. Commands, briefs, change fields, logs and reports
stay out of them.

`schedule test` shows the command or the expanded brief to the person or agent
who asks. The daemon uses a change given with `--event` for that answer and keeps
no copy. `schedule match` reads the last 40 changes of one kind from the
project's event log and shows the tested field. `schedule report` reads one run's
facts and its saved text. These reads call no outside service, and an analyst's
session cannot read a report.

Event schedules store the filter text, activation time and project feed position.
The event log keeps each match with the change's fields and named captures.
The waiting run and any saved retry input keep the cause ids and the latest
matching change with its captures. The part handling the run receives these too.

Daemons sharing the database can read the definitions and each project's
queue. The queue and its events record the next due time, start times used
for limits with their run ids, pending causes, active run ids, retry attempts
and outcomes. Failure events keep up to 300 characters from the first line
of a provider's reason, with recognized credential shapes redacted. A refused
dispatch or a failure with no retries left also keeps that reason in the
queue and shows it under Problems until recovery. Providers should supply
a diagnostic without command output, instructions or secrets.
Missed occurrences include the first and last times and a count. The daemon
resolves zone names with its local time zone database. Problems can identify
a project, file, commit, schedule name, zone and invalid key. The part
handling a request receives the work for that run.

For each command or session the project log and database retain the
definition, matched fields, history boundaries, run id, machine, runner,
account name, paths, commit, timestamps, terminal id, a fingerprint of
the terminal server and machine, the turn of a pending reminder, retry
state and outcome. Command outcomes can include exit status, CPU
milliseconds, peak memory in bytes, a timeout flag and whether the log
was truncated. The project stores the last
1,000,000 bytes of combined command output under `schedule/RUN/log`, and the
run's report under `schedule/RUN/report`. The report is the text a session
submitted, or the daemon's own lines with the outcome, the reason, the exit
status and the measured usage. Recognized credential shapes
are redacted. Avoid printing secrets. Removing the definition leaves
these records and any backups in place.

A schedule with an `issue` table sends the filled title, body, labels and
milestone to the project's tracker, with the run's marker line at the end of
the body. `{changes}` puts up to 16 KiB of the project's recent changes in that
body: their times, kinds, numbers, branches, commits and other fields. Whoever
can read the issue can read all of it, and it stays there when the schedule or
its runs are removed. For each schedule and tracker the database keeps the key
of the last issue opened and, while an answer is missing, the run id and time of
the request. This stays after the runs are no longer kept and after the entry is
removed, and goes when the project is removed. The run's record keeps the
template, the fields of the change that started it, the new issue's key and
address, and one line on what the run did.

A schedule with a `milestone` table calls no service of its own. When it waits
for a milestone to empty, the daemon may read the project's open issues and
milestones once ahead of its next sync. It keeps the count of open issues for
each milestone in memory, and in the database the line that says what the run
waits for, with the milestone's title and count. The catalog of open milestones
in the database holds each one's title, due date and the tracker's number for
it. Followers of the project receive the milestones that a run changed.

A schedule keeps its last `keep` finished runs, 50 by default. An older run's
record, log and report are deleted from the database in the commit that records
the newer run. The events that led to them stay in the event log and in backups.
They hold the run's definition, matched fields, outcome and times, without the
text of the log or the report.

With `report_on` set, the daemon sends the report to the project's tracker or
code host as a comment on the issue or pull request it names. It sends the
first 16 KiB of that comment: the schedule's name, the run id, whether the run
passed, the project id, the keys and addresses of the issues and pull requests
the run made, the reason a search for those was incomplete, and the report.
Command output, the transcript, environment variables and credentials are left
out. A session's text goes out as it was written after the redaction above, so
whoever can read the issue can read it. The comment stays when the run or the
schedule is removed. Delete it on the tracker or code host.

The notice of a failed or missed run holds the schedule's name, the project id
and the first line of the failure's reason, up to 300 characters with
recognized credential shapes redacted, or the count and times of the missed
runs. It goes to clients of the daemon's socket and to the project's `notify`
address (see [Notices](#notices)). The log and the report are left out.

For each comment the database keeps the service, the project's name there, the
issue or pull request, the comment's id, which run it holds, a write under way
with its deadline and the last reason a write failed. That row goes when the
project is removed.

| Service | What is sent | When |
| --- | --- | --- |
| GitHub | `GET /repos/R/issues/N` and `POST .../issues/N/comments` for a first comment, `PATCH .../issues/comments/ID` for a later one. After a lost answer, `GET .../issues/comments/ID` or up to four pages of `.../issues/N/comments`, and the token's login through GraphQL. | Once for each finished run that reports, and once more after a lost answer |
| GitLab, through `glab api` | `POST`, then `PUT`, on `projects/P/issues/N/notes` or `projects/P/merge_requests/N/notes`. After a lost answer, the note or up to four pages of notes, and `GET user`. | The same |
| Jira Cloud | `POST`, then `PUT`, on `/rest/api/3/issue/KEY/comment`. After a lost answer, the comment or up to four pages of comments, and `GET /rest/api/3/myself`. | The same |
| A tracker extension | `tracker.post_comment`, `tracker.edit_comment` and `tracker.find_comments` with the project, the key, the comment's text, id or marker | The same |
| GitHub, GitLab and Jira, for a schedule with an `issue` table | One read of the state of the last issue the schedule opened. One request that creates the issue, with its title, body, labels and milestone number: `POST /repos/R/issues`, `POST projects/P/issues` or `POST /rest/api/3/issue`. After a lost answer, up to four pages of 100 recent issues, or the list of open issues, to look for the marker. | For each run of the schedule; the request only when no earlier issue is open |
| A tracker extension, for the same | `tracker.closed` with the key, then `tracker.open` with the title, body, labels and milestone. After a lost answer, `tracker.issues`. | The same |
| GitHub, GitLab and Jira, to find what a run made | Up to four pages of 100 recent issues and of recent pull requests, open and closed. The daemon compares their texts with the markers and keeps the keys that match. It drops the texts. | When a run ends, and before a run that follows one that ended in the last 24 hours |

The marker in an issue or pull request a run opens names the project id, the
schedule and the run id, and anyone who can read the text can read it. The
daemon keeps the run ids and times of the last 24 hours for that search and
drops older ones when the next run ends.

The runner sends the command or expanded instructions, account settings,
schedule name, project id, repository name, working directory, event fields
and named matches to the chosen machine. The session runtime
can send the brief and files it reads to its provider. The runner writes
up to 1,000,000 bytes of selected changes under `temet-work/runs` in the
target user's state directory, outside the project checkout. The command
helper writes the result in the same private directory. The daemon reads
it in chunks and retries incomplete transfers before cleanup.
After saving the result, the daemon removes the run files and any private
worktree. A failed cleanup can leave files there until a later attempt.
Project checkouts and shared readers' folders stay on that machine.

The runner puts a fresh credential in `TEMET_WORK_AGENT_TOKEN` for a
session. Processes started by that session can inherit it. The terminal
service receives it as environment data. tmux uses a private launch
script. The client sends the credential with each command over the local
socket or through the SSH relay. The log records its digest. The daemon
accepts the credential for that live run's result, for reads, and for the
changes its schedule's `allow` list names, and clears the active digest on
completion. The credential reads only the project's own repository through
`repo` and `pull`. The log records a label, milestone, filing or cleanup the
session asked for as it records a person's, without naming the run. Terminal labels contain the server fingerprint,
machine name, run id and attempt number. Keep credentials out of labels
and results.

## Checks before merges

The runner sends the issue id, reviewed commit, command, timeout and checkout and worktree
paths to the machine named by the merge stage's `on`, or runs locally
when `on` is absent. The command uses that machine's credentials and may send data to
services it calls. The `merge-check` worktree's Git metadata keeps the latest output until
another run replaces it and a result for each issue and pair of commits until the worktree
is removed.

The project record keeps the issue and pull request head being checked and, on success,
the default branch head that passed. The event log keeps both commits, the result and
the last 30 lines of output, capped at 4 KiB. `MergeCheckReleased` records the issue, repository, execution and attempt when a
waiting issue gives up a check that is not running. A failed check also puts that output tail
in a result note on the issue. The note has the same readers as other issue notes.

## Commands after merges

The project record keeps the execution number even when its queue empties. For
each waiting issue it keeps the covered commit and its order, completed stage
names, remaining commands, checks, machines, timeouts and any failure. When a person
starts a stage newly put before the failed one, it also keeps the failed stage's name
and output until that stage runs again. The
active stage records the issues it covers. An issue keeps the repositories that
still owe it a result. A result event holds the project, commit, execution key,
outcome and last 30 lines of output, capped at 4 KiB. Each covered issue gets a
result note with the stage name, commit, execution number and output tail.
Failures also appear in Problems and reach configured notify channels, with the
issue ids and the command that starts the stage again. That start is recorded like
any other `start ISSUE --stage STAGE`. An issue's saved stage list can hold
`started_by: person` on a stage only a person starts.

The runner sends the command and optional check, project, commit, timeout,
worktree path and execution key to the selected machine. The key includes a
digest of the project, stage, execution number, command settings, commit and
covered issue ids. The worktree's Git metadata holds the output, a lock while
the command runs and a saved result for recovery. The output and result stay
there until replaced or the worktree is removed. Commands use that machine's
existing credentials and may send data wherever the project's command specifies.

The desktop app requests an agent's terminal screen through `screen` when AgentPane opens
and each second while that pane is shown, its window is active, the daemon answers and the agent
has neither ended nor been stopped by a person. It sends the agent id; the
daemon reads through the runner on the agent's machine and returns the screen text.
The app keeps the last screen in memory until the pane closes, including across a failed
read. It writes no terminal screen to disk. The agent view also includes effort and start
time in milliseconds. A manual resume records `AgentResumeAsked`, `AgentByPerson` and the agent's `by_person`
flag, alongside the existing start and session-resume events and `resumed_from` lineage.

Only a person token can request `called`, `points` or `resume-agent`, including through
MCP. The daemon checks the token before reading archived records or contacting the
runner. Command steps use the result note or failure already stored with the issue.
After a reader moves, the original step still identifies its session and time range.
If the reader has ended on an archived issue, the daemon uses its linked steps to
load that issue's records for this request. The caller receives only the requested
step's rows.

For a session read the daemon sends the step reference, time range, machine, role,
runtime, session id, work folder and applicable account or configuration paths to a
helper on the recorded machine. For a client step these can include named account
folders on that machine. The helper reads the local transcript on demand. It returns
agent types, first lines of instructions or prompts, file paths, times and point ids
as requested. Excerpts can contain private text. Each line is limited to 240 characters.
The daemon passes these rows to the caller without logging them or adding them to
the view. Full and followed views include the runner's terminal id while known and
the daemon's current resume decision. The terminal id comes from the runner feed.

The start record for an agent's stage can include the work folder and configuration
home. `AgentResumeAsked` keeps the selected point id, which includes a digest of
the transcript prefix. The runner receives the point, new session id and destination
home. It copies the prefix locally into the runtime's session storage, with the same
retention as other sessions. The prefix may include full prompts, replies, tool inputs
and outputs. It stays on that machine during the copy. A complete copy can remain
if starting the terminal later fails. The resumed runtime uses its usual service
and account. The daemon records the new session id and the source agent.

Resuming an archived agent looks up its issue by agent id and reads that issue's stored rows
into the daemon before validating the request. PostgreSQL uses the agent's primary key;
this reads one issue rather than loading the history of every ended agent.

An open issue pane reads the tracker's last synced description, label names and colours,
assignee and author names, opened and closed times and comment count through `issue --json`.
These fields are cached by the tracker part; they add no event to the log. The pane also
reads pull request titles, base branches, states, check names, links and failing output,
changed paths and line counts, and pages of activity with the event time, kind, bounded
words, agent, machine and related item. Activity never serializes raw events or launch
credentials. The files reply applies the same hidden-path exclusions as the text diff.
Notes, messages and usage already sent with the followed issue are now drawn in its pane.

The pane keeps these reads in memory until it closes. It refreshes when the issue changes,
at most once per 10 seconds per read, with no idle polling. Opening the label picker
reads the repository's labels through `repo`; a label change sends the issue number and
complete set of label names through the existing `write` operation.

`temet-work tracker`, `label` and `assign-milestone`, and the MCP tools of the same names,
read that repository state once over the daemon's socket. The client prints only the issue's
title, labels, milestone, version and unconfirmed writes, and the repository's label and open
milestone names and descriptions. A change sends the same `write` operation.

## The Claude Code plugin

The plugin in `plugin/` holds a manifest, instructions and two scripts. It has no credential,
hook or background process. Claude Code saves the `mcp_access` choice in the user's
`settings.json` and starts `temet-work mcp` in each session that has the plugin. What the MCP
tools and the skills' commands print goes to the session's model provider, as anything else
the session reads does. That includes issue text, pull request titles, notices and status.

`release-notes` reads the daemon's merge history and local Git history. It sends the version,
the merge commit and the notes, which hold pull request titles, numbers and commit subjects,
to GitHub through `gh`, with the sign-in `gh` has on that machine. It makes a draft release
only. `disk-sweep` reads file times, sizes and Git's ignore rules in the project's checkout and
worktrees, removes folders there and sends nothing. A scheduled session's report can hold
the paths it removed.
