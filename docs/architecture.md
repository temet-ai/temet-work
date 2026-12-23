# temet-work architecture

This document says how temet-work's code is divided, which rules keep the divisions in
place, how it is extended and how it is tested. Each rule that a test checks names that
test.

## What the system does

temet-work runs groups of coding-agent sessions through tickets: it refines a ticket,
works on it, coordinates the agents, reviews the change, checks that it is correct,
merges it, and takes the next ticket. It works across repositories, and
groups of sessions work side by side without waiting on each other. Agents decide with a
recorded default and carry on; a person reads those decisions afterwards and can overturn
them. Nothing in the loop waits on a person.

## Processes

| Process | Owns |
|---|---|
| `temet-workd`, the daemon | All state and all work. It keeps running when every window is closed. |
| PostgreSQL | What the daemon keeps: its events and the objects they made, in the schema `temet_work`. The daemon does not start without it (`docs/configuration.md`, "The database"). |
| herdr-core, or a tmux server of the daemon's own | The terminals agents run in. They outlive the daemon too. |
| The desktop app (GPUI) | Nothing. It draws the daemon's view data and sends commands. |
| `temet-work`, the CLI, and its MCP server | Nothing. They send the same commands and read the same view data as the app, so an agent sees what a person sees. |
| The status page, inside the daemon (`src/web.rs`) | Nothing. Served over HTTP only when the machine file sets `web`, it reads a public view the loop publishes (`PublicView`, `crates/view/src/public.rs`) and holds no sender to the loop's inbox, so it runs no command. It also holds a read-only store ping for `/health` (`docs/commands.md`, "The status page"). |

The app, the CLI and the MCP server reach the daemon through one transport interface
(`Transport` in `src/socket.rs`): a client sends a request and gets a reply, and has no
idea how it travelled. There are three implementations: the daemon's local socket;
SSH (`ssh HOST temet-work relay`, which copies one JSON line to the daemon's socket on
its machine, and refuses a client whose build is not the running daemon's); and TCP
with a token (`Tcp`), to the address the daemon's machine file names in `listen`, on a
private network. `TEMET_WORK_DAEMON` picks one. An SSH address carries the daemon's
socket as its path (`ssh://omit/run/user/1000/temet-work/daemon.sock`), because sshd
passes no environment and a second daemon on one machine has to be told apart; no path
means the default socket.

A string in `listen` binds a plain `tcp://HOST:PORT` listener. A table with `address`,
`certificate` and `key` binds a TLS-only listener. `temet-work token --tls` makes the
self-signed certificate and key beside the TCP token. The daemon checks them at startup
and reads them again on each connection's thread, so `--tls --new` takes effect on
the next connection.

For `tcps://HOST:PORT?sha256=HEX`, the client pins the SHA-256 digest of the daemon's
DER certificate. Without the query it reads `tls-fingerprint` beside the token.
The pin identifies the daemon independently of host name, expiry and public trust
roots. Rustls verifies the handshake signature with the certificate's public key.
The server reads TLS records outside the lock on its connection state, so a
`watch_summary` writer can send updates while the reader waits for a request
(`src/tls.rs`). The TLS handshake and hello share the first-line deadline.

The first application line carries the TCP token (`src/token.rs`), build and machine
name. The daemon closes a connection with a wrong token without an application reply
and refuses another build as the relay does. Each request then goes through the same
sender checks as on the socket ("Who sent a command", below).

The desktop app has a window for each daemon a person opened, each with a connection and a page
of its own, and connects to no other (`app/src/windows.rs`). A person adds a daemon by a name
and its socket; the name is a label and says nothing of which process answers there. For that
the app asks `{"ask":"run"}` first on each connection. The page remembers the run whose board it
drew, and a command made from that board goes out only on a connection where the same run
answered, so a daemon that took over the socket is sent nothing a person meant for the last one.
An answer from an earlier run changes nothing on the new board. `app/src/live.rs` is the one
place that wires a page to a daemon, for the app's windows and for `app/examples/drive.rs`.

A local agent gets the absolute path of its daemon's listening socket in
`TEMET_WORK_SOCKET` and an empty `TEMET_WORK_DAEMON`. The daemon resolves a relative
socket path in its startup directory, before the agent changes to a worktree. For a
socket passed by the service manager it reads the pathname from the listener.
A remote agent uses SSH and needs an absolute path for a custom socket.

## Crates

The workspace has one small core, the parts, and the services. A part is one job of the loop
(`crates/parts/<name>`): it holds that job's contract and logic and depends on the core only. A
service is one outside tool (`crates/services/<name>`): it depends only on the parts it serves,
and serves each from a module of the part's name, behind a feature of that name. GitHub serves
two parts, so `github::tracker` and `github::codehost` share one crate and its REST client,
`github::rest`. No part depends on another part or on a service, and no service on another
service. One more crate, `temet-work-conformance` (`crates/conformance`), holds the contract
checks of the four families an outside extension can serve (tracker, code host, runner, runtime)
and runs them against every adapter in this repository; only the root package depends on it,
for `temet-work ext test`. This table is the design; the one after it says what each crate holds today.

The core is the crates that `[workspace.metadata.core]` in the root `Cargo.toml` lists, each
with the core crates it may depend on: `temet-work-model`, then `temet-work-world`, then
`temet-work-command`, then `temet-work-view`, then `temet-work-scores`, then `temet-work-core`.
The model holds the values and the rules that need no world, the world crate holds `World`, its
loop and the `Part` contract, the command crate decides what a command does in a world, the view
crate says what people and clients see of one, the scores crate says how well issues, steps and
agents did, and `temet-work-core` holds the host. No core crate may hold more than 60,000 lines
of Rust, tests included, so that they compile beside each other. A method of `World` is in the
world crate. Code above it that takes a world is a function of its module, except `check`,
`events` and `versioned_events`, which are the trait `Commands`. Each crate gives the names of the ones below
it under the same paths. A part's shipped code builds with `temet-work-world`, and only its tests,
which run it on a host, use `temet-work-core`. Two parts still ship with the core: `mirror`, for
the contract its services run, and `store`, for the names its services' tests take from it. Every
rule about
the core holds for each of them: no I/O, no tool or service name, no dependency on a part. A
core crate is the package `temet-work-<name>` in `crates/<name>`. `scripts/check-changed` and
`tests/parts.rs` read the same list.

| Crate | Depends on | Holds |
|---|---|---|
| `temet-work-model` | nothing in the workspace | The types the core works with and the functions that take no `World`: ids, objects, events, effects, commands, settings values, launches and the `Outcome` of a part's work; reading a stage file, a project's and a machine's keys (`files::KEYS`) and schedules; and the text of a brief (`brief`). Its `fixture` feature holds the values its tests share with the core's, and only a dev-dependency turns it on. |
| `temet-work-world` | `temet-work-model` | `World` and what it decides: applying an event and the effects that come of it, replay, loading and comparing objects, placement, launches, reviews, merges, stages and settings. The `Part` trait. Its `fixture` feature holds the worlds its tests share with the core's, and only a dev-dependency turns it on. |
| `temet-work-command` | `temet-work-model`, `temet-work-world` | What a command does in a world: the trait `Commands` (`check`, `events`, `versioned_events`), who may send one (`sender::admit`), the version it was made against (`version`), and the rules of each command in its module. Its `fixture` feature is for tests, as the world's is. |
| `temet-work-view` | `temet-work-model`, `temet-work-world`, `temet-work-command` | What people and clients see of a world: view data (`view`) and its text (`text`), what changed for a follower (`follow`), lists, the daemon's reply (`reply`) and the public view (`public`), and the daemon's start records (`starts`), which the app and the daemon read. The views recorded from the daemon are in its `tests/fixtures`, which the desktop app's tests read too. Its `fixture` feature is for tests, as the world's is. |
| `temet-work-scores` | `temet-work-model`, `temet-work-world`, `temet-work-command`, `temet-work-view` | How well issues, steps and agents did: scores folded from the event log (`scores`), trends (`trend`), replays compared with what was recorded (`replay`) and conflicts between stages (`stagecheck`). Its `fixture` feature is for tests, as the world's is. |
| `temet-work-core` | the five above | The host (`Host`), which logs each event, applies it and offers its effects to the parts, and what only the host uses. With the crates below it, the core is: the objects (area, project, milestone, issue, plan, check, group, agent, decision, rule, experiment), the settings chain (`docs/settings.md`), the work loop as a pure state machine (an event goes in, state and effects come out), commands, and view data with a text form. The scores of issues and steps (`scores`), a pure fold of the event log with the build's catalog. Experiments (`experiment`): which arm each issue that joins one gets, which experiments are due, and whether a variant is kept, judged from the scores the daemon folds from the stored log and hands it. The `Part` contract. Eval cases (`cases.rs`): the split by a hash of each case's id, the judge of a case's runs, its versions and canaries, and the slot a case's run takes after every issue. Analyses and offerings (`offering.rs`, `trend.rs`): which score groups fell in a trend read, when a group's analysis starts and ends, what an offering may name, the gates it goes through, and what an analyst may not read. No I/O, no tool or service names, no UI types. |
| `tracker` | core | The tracker contract, its wire types and the schema made from them (`tracker::wire`, `schema/tracker/v1.json`), and a fake. Its contract tests are in `temet-work-conformance`. |
| `runner` | core | The runner contract: start a labelled terminal, read it, send to it, wait on it, follow its events. Its wire types and schema (`runner::wire`), and a fake; its contract tests are in `temet-work-conformance`. |
| `harness` | core | The harness contract: start an agent's session in a harness (Claude Code, Codex, Gemini CLI, opencode, Antigravity CLI) with a brief, a model and an effort, say which models, efforts and permissions each takes, which paths each loads as instructions, tell working from idle, start a session as an agent file where the harness takes one (`agent_args`) and say whether its usage reading gives a running cost (`reports_cost`). Its wire types and schema (`harness::wire`), and a fake; its contract tests are in `temet-work-conformance`. |
| `codehost` | core | The code-host contract: read a pull request and its CI with each failing check's log, merge it, read the main pipeline after the merge, give a repository's clone address and the ref of a pull request's head; report each commit that lands on a default branch with its pull request, the issues that pull request closes and the commits it reverts (`Landed`); and, for eval cases, list the issues merged pull requests closed (`CodeHost::merged_closers`) and read a merged pull request's commits (`CodeHost::merged_pull`), refused as not offered by a code host that does not say. One shared bare copy of each repository, beside the event log, that a pull request's change, a file, a search, functions and call sites, the project's own file and the change a `ready` names are read from without a checkout. Its wire types and schema (`codehost::wire`), and a fake; its contract tests are in `temet-work-conformance`. A project's code host can differ from its tracker. |
| `store` | core | The store contract: `load` everything kept (an eval case without its diff and text), read a project's eval cases and one case whole (`Store::cases`, `Store::case`), and `commit` a run of batches (each batch's events and the objects they changed) all or none; read the kept events after a cursor, follow them as they are committed, and take, renew and check claims, the leases that say which daemon decides for a stream (a project, an issue, or what is under neither). A fake in memory that a test can hold or make fail, and the contract tests every store service runs. |
| `mike` | core | Optional. Writes each note recorded in a Claude Code session to mike as a session note on that session; reads each session step's corrections, verdicts and lessons back once mike can have judged it, and reports them as `StepFeedback`; and posts each step's outcome to mike once its issue is done, reported as `StepOutcomeSent`. |
| `mirror` | core | The mirror contract: a repository's state for an outside client that would otherwise read the service itself, and the writes it sends under ids of its own (make an issue, set labels, set a milestone, merge), each made once. A fake and the contract tests. |
| `notify` | core | The poster contract (post one text to the address a reference, `env:NAME` or `file:PATH`, names), a fake and the contract tests; turns each notice the host offers into one text and posts it to the address the project's `notify` setting names, one at a time per address, trying again on its own timer. |
| `github` | tracker, codehost, mirror | GitHub as a tracker (`github::tracker`), as a code host (`github::codehost`) and as the mirror's service (`github::mirror`), GitHub's REST API as all three call it (`github::rest`): conditional reads with ETags, writes sent once, timeouts and body caps, lists read page by page; and a repository's webhook deliveries from a channel (`github::channel`). Neither names anything of temet-work. |
| `gitlab` | codehost, tracker | GitLab merge requests (`gitlab::codehost`) and issues (`gitlab::tracker`), both through the `glab` command, which `gitlab::glab` runs for both: one transport, one way to name a project in an API path and one way to read `glab`'s errors. |
| `jira` | tracker | Jira Cloud (REST v3, `curl`). |
| `local` | tracker, codehost | A project kept in a folder (`TEMET_WORK_LOCAL/NAME`: `issues.json`, `pulls.json`, `repo.git`), for `repo = "local:NAME"`. It reads and refuses every write, appending each to `NAME/writes.jsonl`: what a replay's daemon runs against (`local::tracker`, `local::codehost`), with its stand-in behind `fixture`. |
| `herdr` | runner | herdr-core, the build's default runner. |
| `tmux` | runner | tmux, on this machine, for `runner = "tmux"` (`tmux::runner`). Its tmux calls are in `tmux::server`, over a `tmux::shell::Shell` that runs one command, and name no runner type, so another runner that reaches a shell some other way is a second adapter in this crate over its own shell: the place an Amazon Bedrock AgentCore runner (#286) goes, as `tmux::runner::Tmux::default().id("agentcore").shell(...)` behind a feature of its own. |
| `webhook` | notify | An incoming webhook, such as a Slack channel's (`webhook::notify`): one HTTP POST of `{"text": ...}` through reqwest. |
| `jsonl` | store | The event log in one file, one JSON line per event (`jsonl::store`), which daemons kept before the database. Only `temet-workd import` reads it, to move a log into the database; no daemon runs on it. |
| `postgres` | store | PostgreSQL as the store (`postgres::store`), on sqlx with runtime queries only: the migrations, every SQL statement as a file under `sql/`, the connection pools and the follower's `LISTEN`. The only crate that may use a database driver. Built in with the root's `store-postgres` feature, a default one. |
| `temet-work-conformance` | core, tracker, codehost, runner, harness; every service, in its tests only | Each family's contract checks (`temet_work_conformance::tracker::check` and the others), which a bridge to an adapter outside this process can run too, and the rule that says whether a schema change is major or minor (`temet_work_conformance::schema`). Its tests run the checks against every adapter in this repository, each on the stand-in its service keeps behind its `fixture` feature; check that each committed `schema/<family>/v<major>.json` is the one the family's wire types make; and fail when a service serves a family no test runs. `tests/live.rs`, behind its `live` feature, runs them against the real services. |
| `claude` | harness | Claude Code. |
| `codex` | harness | Codex. |
| `gemini` | harness | Gemini CLI. |
| `opencode` | harness | opencode, which reaches OpenRouter and its other providers. |
| `agy` | harness | Antigravity CLI, which runs Gemini and Claude models on a Google sign-in. |
| `bridge` | harness, runner, tracker | The subprocess bridge to a runtime, a runner or a tracker from outside the repository: a program the machine file's `[[extension]]` names, spoken to in JSON-RPC lines over its standard input and output (`bridge::rpc`), as `bridge::harness`, `bridge::runner` and `bridge::tracker`. It reads an extension's manifest and narrows it to what the machine file grants (`bridge::manifest`), starts the program with that (`bridge::launch`), held to it by Landlock where the kernel has it (`bridge::confine`) and reads its secrets at each call (`bridge::secret`). |
| `inspect` | mike | mike's inspect API as the mike part's service (`inspect::mike`): session notes and outcomes posted, and a session's operator turns, verdicts and lessons read, over HTTP through reqwest. |
| `temet-work`, the root package | core, and each part behind its own feature | Wiring: `src/lib.rs` registers the compiled-in parts. `src/replay` runs `temet-work replay`: it drives sessions through the harness and runner parts, records each as a step on a daemon behind `ReplayDaemon` (a spawned `temet-workd` on the `local` service, or a host in process in tests) and scores them with `temet_work_core::replay`. |

The desktop app will be the one front-end crate. It may depend on the core only, and it
is the only crate allowed a UI library. The window is designed in it: its tokens
(`app/src/theme/tokens.rs`), rules and parts (`docs/ui.md`).

What exists today:

| Crate | State |
|---|---|
| `temet-work-core` and the core crates below it | the objects, the work loop, the host that routes effects to parts, agents' briefs, the state as text and, beside it, as view data (`view.rs`) that the `view` command answers with, the daemon's reply, and the rule for where its socket is. The host applies each event at the time it logs it with, so the world knows when each issue last changed and when each agent's state last changed, with the state it held in each of the last 30 minutes, and puts in the world after each batch the web addresses the tracker and code-host parts give, the program that reads each live agent's session, which the harness part gives, and each live agent's latest reading, which the runner part gives. The loop decides one thing from a reading: a review block that sends an issue back to an author holding at least `fresh_at` tokens of context goes to a fresh author. Readings are not in the log, so that is decided when the reviewer's command becomes events, and logged as its own event (`AuthorRenewed`) before the verdict, which a replay follows |
| `runner`, `harness` | the contracts, their wire types and schemas, and a fake each; the contract tests, in `temet-work-conformance`, fail on a runner which types into a prompt or a harness which drops the model. The harness part turns a decision to start an agent into a program, with a fresh session id for a runtime that takes one, and gives the program that reads each live agent's session on its machine (`temet-work agent-usage`) and the program that reads each account's usage windows (`temet-work account-limits`, one per runtime and machine with a live agent, or per `[[account]]`). For an agent the loop started under an `[[account]]` (`Launch::account`, chosen by `World::account_pick` in `crates/world/src/accounts.rs` as the first listed account of its runtime and machine), it puts the account's folder in the runtime's own variable (`Harness::account_var`: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`) in every program it gives for that agent: the start, the trust step, the usage and limit reads and the resume. For an agent that runs a corpus variant (`Launch::variant`, from the `variant` setting) with config or work pieces, it also builds that agent's own config folder before the trust step (`temet-work corpus-folder`, `crates/parts/harness/src/corpus.rs`): the login folder with the variant applied, in `variants/` beside the event log, which takes the place of the login folder in the runtime's variable in the start, resume and trust programs (the sign-in stays read from the login folder, through `Corpus::credential_var` where the runtime cannot link it); the runtime's service says where each piece goes (`Corpus::corpus_layout`, `Corpus::variant_edits`, a trait of the harness part beside `Harness`, so the harness contract and its schema are unchanged). It also gives each account's sign-in check (`temet-work signed-in`), which the runner part runs on the account's machine every ten minutes (`CHECK_SIGN_IN_EVERY_MS`) and lists under Problems while an account is not signed in or cannot be checked; the runner part runs both once a minute (`READ_USAGE_EVERY_MS`), keeps the latest session reading in memory, checks each window (`temet_work_core::usage::check`) and reports it as `UsageRead` only when its figures changed, reads the free space on the disk of each machine's work folders once a minute (`READ_DISK_EVERY_MS`, `crates/parts/runner/src/disk.rs`) and keeps the latest reading in memory for the host to put in the world, and starts each agent in a labelled terminal, reports the agent's state, holds text for an agent until its turn ends, and text about a paused issue until it is no longer paused, and types `continue` into an agent whose usage limit has reset. A terminal reported gone (its program ended by itself, or it was stopped or removed) or lost (its program was lost, as to a signal or a reboot) ends its agent in that poll, and the end records whether the program was lost. The daemon kills and removes the terminal, so nothing stays under the agent's labels, such as the shell herdr-core puts in place of a lost program. Any stop that fails is tried again a minute after the last try, until it works or the runner answers that the terminal is gone or unknown: a stop the loop asked for, the stop of an ended agent's terminal, and the stop after an agent's last reminder while the agent stays idle and its issue still waits on it. When the agent had not ended, the stop that works, or that answer, reports it ended. A gone or lost terminal of an agent that has already ended, as after a restart that lost a stop, is stopped once. Before an author starts in a worktree or a main folder, the runner part prepares the folder as work on its machine (`Effect::Prepare`, `crates/parts/runner/src/prepare.rs`): a missing worktree starts on the issue's selected branch (`docs/configuration.md`, “Worktrees”). The runner reports a branch held elsewhere through `Part::branch_holds` until it can prepare the folder; a main folder is only checked to be clean on its default branch, and otherwise its issue waits, saying why. Then the project's `setup` runs there, and only then is the folder reported prepared (`FolderPrepared`). One folder is prepared at a time, programs that change one checkout's worktrees run one at a time, and a folder whose preparation failed is tried again a minute later. The part also switches a main folder back to its default branch after its issue merges or its tracker closes it, as when a person merged the pull request on the code host, when nothing there is uncommitted, and removes clean author worktrees on release or removal from configuration (`Effect::RemoveWorktree`). It reports `WorktreeLeft` for a dirty worktree and `WorktreeRemoved` after removal. One worktree is removed at a time, and a removal that failed is tried again a minute later. It runs a plan's bug test (`Effect::RunBugTest`, `crates/parts/runner/src/bug_test.rs`) in the issue's first work folder before a review round: under a lock directory under the folder's git dir, only in a worktree or clone that is clean and at the head the ready read, at the merge base with the change's added or edited test files and then at the head, each run ended after `bug_test::LIMIT`; it puts the folder back on its branch after, or, after a program that ended badly, with a program of its own before it reports. It reports `BugTestRan` with both outcomes and each run's last lines, or why it did not run. It runs an eval case's tests the same way (`Effect::RunCase`, `crates/parts/runner/src/case.rs`) in the project's case worktree, `cases-PROJECT` beside its worktrees, which it makes from the project's first work folder and keeps: it fetches the case's pull ref, checks out its head, runs the project's `case_test` at the base with the head's test files and at the head, with `TEMET_WORK_CASE_TESTS` at both, and reports `CaseRan` |
| `herdr` (`herdr::runner`) | the herdr-core socket client; puts each agent's terminal on the herdr app's screens by starting it with `herdr.space`, `herdr.tab` and `herdr.name`, one space per group, one tab per issue and one for the group's investigator; labels every terminal with `program`, the first word of its argv. An agent whose program was lost has ended even when herdr-core has put a shell in its place, as it does in a terminal the herdr app keeps: a listed terminal reads as lost while it is live with a `reason` (the shell is coming), or once its argv no longer starts with its `program` label (the shell is there). A terminal started before that label reads as lost when it is an agent's and its argv is one word, since no agent is started as one word. herdr-core's `lost` event reads as lost too; a `finished` terminal and a `finished` or `removed` event read as gone. A terminal missing from the first list after the client subscribes again, which follows a lost connection after which herdr-core may have restarted, reads as lost with the labels it had, so its agent ends as lost, not gone; one missing from a newer list on the same connection (after `missed`) was removed, and reads as gone. Each request goes on a connection of its own, reusing up to four that are idle, so five starts reach the core at once. A call that sent nothing, because the event subscription or its connection could not be opened or the request could not be written, fails as unreached, so a stop that never reached herdr-core is told apart from one whose kill may have landed (`rm` timing out or refusing, the connection closing after the kill). A request whose line cannot be written on a connection kept from before, as after herdr-core restarted, is sent once more on a new connection, so a stop after a restart reaches the new core. Each update carries herdr-core's turn count, read from `turn` on every listed terminal and kept current from `created` and `turn` events; a `turn` event is reported with the status the terminal last reported, which it does not change. A terminal's latest status, which the runner part reads before the stop after an agent's last reminder, comes from the updates herdr-core has sent that the part has not taken yet, and reading it leaves them for the next time the part is asked what is due. The thread that follows the subscription wakes the loop after each event, so a terminal's new state is in the world at once. A send that waits for an idle agent reads the status the subscription last reported and asks the core only when none is held, and a stop whose kill finds the terminal still live waits for the subscription to report its end (at most 2 s) before it removes the terminal, with no timer. The part opens a lost subscription again after 5 s, then after twice as long each failed try, up to a minute; passes the runner contract against a live core (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(herdr)'`) and opens nothing in other test runs |
| `tmux` (`tmux::runner`) | agents in detached sessions of a tmux server of the daemon's own on this machine, `tmux -L temet-work-XXXXXXXX -f /dev/null`, where the eight hex digits are an FNV-1a hash of the event log's path, so each daemon has a server of its own and finds its sessions again after a restart, and the server never reads a person's `~/.tmux.conf`; every tmux call runs with its environment cleared but for `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`, `TMPDIR` and `XDG_RUNTIME_DIR` (`tmux::shell::KEPT`). A program and its environment reach the pane through a script of mode 0600 in `tmux/` beside the event log, which the pane's `sh` removes as it reads it, so no tmux command line holds an agent's secret or brief; a script whose session is not on the server is removed at the first poll. Labels are kept as the session option `@temet-work-labels`. A thread polls once a second: one list of the sessions, then each one's screen, read by `tmux::screen::classify`, whose markers come from recorded Claude Code, Codex and agy screens (`crates/services/tmux/tests/screens/`): a prompt's marker is blocked, "esc to interrupt" and the like, or agy's "esc to cancel" footer, working, an idle input line between turns, and anything else unknown, never working. A send with `only_if_idle` to a screen in a turn or one it cannot read is refused as busy, and a send to a prompt as blocked. Each time a session leaves working its turn count goes up and is stored on the session (`@temet-work-turns`). A session gone from the list, or whose pane is dead, is gone; tmux cannot tell a lost program from one that ended, so nothing reads as lost or as an error. A start or an `exec` on another machine is refused. Passes the runner contract replayed from a recording of the live run (`crates/conformance/tests/recordings/tmux-runner.jsonl`, written by `TEMET_WORK_SANDBOX= TEMET_WORK_RECORD=1 cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(tmux)'`), and reaches no tmux in other test runs. The live run starts its sessions on a tmux server of its own, `tmux -L temet-work-contract`, and a change to the calls `tmux::server` sends needs a new recording |
| `claude`, `codex`, `gemini`, `opencode`, `agy` (`claude::harness`, `codex::harness`, `gemini::harness`, `opencode::harness`, `agy::harness`) | pass the harness contract, which checks the model and the effort; the harness part runs the runtime the loop names in the agent's brief, else the build's default, `claude`. Claude runs `claude --permission-mode auto --session-id ID`, Codex `codex --approve-for-me` (workspace-write sandbox, automatic approval review), Gemini CLI `gemini --approval-mode yolo --skip-trust --session-id ID`, opencode `opencode mini --standalone --model PROVIDER/MODEL`, Antigravity CLI `agy --dangerously-skip-permissions --settings JSON`, whose settings trust the folder and name the status line that keeps the conversation's id (`agy::harness::statusline`); each maps `permission` and effort as `docs/settings.md` ("What each runtime takes") lists, and all pass on the one `PASSED_ON` list from `harness`. Claude and Codex read their own session files for an agent's context and usage: Claude's transcript by its session id, Codex's rollout by its folder, start and first prompt (`docs/findings/session-usage.md`). Claude and Codex also read the account's usage windows: Claude through the status line each agent starts with (`--settings`, `claude::harness::statusline`), which keeps the windows in a file under the state folder and runs the person's own status line; Codex by asking `codex app-server` (`codex::harness::limits`). Gemini CLI, opencode and Antigravity CLI have no usage reader. No agent has been started on Gemini CLI or Antigravity CLI |
| `tracker` | the contract (issues, milestones with due dates, the address of a project's issues, comment, close, reopen, create, retitle, which sets an issue's title for a person's refine, and block, which links an issue as blocked by another, for a filing's `--depends-on` and for `temet-work depend`), its wire types and schema, a fake, and reading "Depends on" lines for a tracker that keeps no blocked-by links. A link made is logged at once with its time (`DependencyLinked`), and a sync whose list lacks it keeps it until a list includes it or ten minutes have passed, so a list read before the link does not let an author start early. A tracker that does not link (`Tracker::links`) gets a filed issue's dependencies as a "Depends on" line at the end of its text. The part syncs each project once a minute, or, while the project's webhook channel is connected, when a delivery says its issues changed and once after each connect ("The event loop", below), reports only changes to issues and to the open milestones and their due dates, keeps each open issue's text from the last sync in memory for `temet-work issue`, and closes an issue after its last pull request merges and any after-merge commands pass. A refiner can file pieces with `temet-work file --part-of ISSUE` in the same project and group. The loop records their ids on the parent. Once the refiner submits the plan, the parent waits without an author. When every piece is done, by merge or tracker closure, the tracker part posts a comment naming the pieces on the parent before closing it. A close in the tracker is not passed to the loop while the issue merges, since its pull request may have closed it; an issue being merged keeps the text of the last sync that listed it. Any other close is a person's and finishes the issue. A title a person's refine wrote is kept against a sync that still lists the old one, as Jira's search does for a while, until a sync lists it or ten minutes have passed |
| `github::tracker` | issues and milestones through GitHub's REST API with `github::rest`, in the daemon's process; a project's webhook channel through `github::channel`, where an `issues`, `milestone` or `label` delivery says to sync; issues filed, closed, reopened, retitled and linked as blocked by another (GitHub's blocked-by relationship, read and written); signed in with `GITHUB_TOKEN` or `GH_TOKEN`; passes the tracker contract against a fake of the API that answers with responses recorded from GitHub (`github::fixture::Issues`) and, read only, against GitHub (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(github_passes_the_tracker)'`) |
| `jira::tracker` | issues, fix versions as milestones, comments, new issues, summaries set with a PUT of `fields.summary`, and transitions to Done and out of it through the Jira Cloud REST API with `curl`, signed in from `JIRA_URL`, `JIRA_USER` and `JIRA_TOKEN`; same contract, on recorded output (`jira::fixture`); the live run reads one project (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(jira)'`) |
| `gitlab::tracker` | open issues of the type issue, read 100 a page, and the active milestones of the project and its groups, through `glab api` and its sign-in; notes, new issues in a milestone by its id, and closes, reopens and titles set with a PUT of the issue. A milestone's open count is taken from the last listing of the project's issues, held in memory, so a milestones read is one `glab` run; passes the tracker contract on recorded output (`gitlab::fixture`) and, read only, against the GitLab project `GITLAB_CONTRACT_PROJECT` names (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(gitlab)'`) |
| `codehost` | the contract, its wire types and schema, and a fake; its contract tests are in `temet-work-conformance`. The part reads each pull request in review, or waiting for a person to start its review or merge, every 30 seconds, or, while its repository's webhook channel is connected, when a delivery names it or the whole repository, once after each connect, and once when it enters review or a new round; with its CI until CI has finished for the round and then without it, reports a conflict and each one a person closed, and otherwise reports CI finished once it has on all of an issue's pull requests, with the names of failing checks; a pull request in review that still shows no run at a later read, while its repository's `ci` is true, is listed as a problem until it has one; it merges them when the loop asks, in the plan's order, each after the previous repository's main pipeline passed, and sends a draft back to its author in place of merging it. A pull request a person closed without merging, found at a read in review or at the merge, is dropped from the issue and its CI no longer counts; the issue goes back to its author, or, already there, gets one more fix, and its running reviewer and arbiter are stopped, so the author reopens it if its branch still exists or opens another, and names that with `ready`. Each pull request's branch is reported the first time a read finds it and again when it changes, and an author's brief names it with how to check it out. It reads each project's own file, `.temet-work/config.toml`, and the brief files it names from the copy at the head of the default branch: when the daemon starts, every `sync_every` while the project's channel is not connected or the last read failed, at once when the channel delivers a push to the default branch, and once after it connects again; a read whose head is the commit the world read last fetches that head and reads nothing more, and only a new commit is reported (`ProjectFileRead`), so a pull request that changes the file counts only once it merges; a read that fails is listed as a problem until one works. It carries out `CheckReady`: before an author's `ready` counts, it reads the change of each pull request the issue has open once it does, from the copy at the pull request's head against where its branch left the default branch, as `change` does, and refuses the ready, naming each file, when any adds, edits or removes a file under `.temet-work/`, since only a person changes a project's configuration; otherwise it reports the `PullRequestReady`, while the issue is still being worked on. The same read lists, from the diff of the `.rs` and `.py` files from the merge base to the head (`git diff -M`, `codehost::tests_diff`), the test functions the change removes, the assertions it removes from test files or from a removed test, and the skips it adds (`#[ignore]`, `@pytest.mark.skip`, `@unittest.skip`, `pytest.skip(`); a test of the same name added elsewhere is a move, not a removal. The list goes on the `PullRequestReady` with the first repository's merge base and head, into the reviewer's brief and the round's record (`temet_work_core::tests_changed`). The socket's `ready` waits on that work, as `file` and `refine` wait on theirs; a part with no copies leaves the check to no one, and the ready counts as before. A commit can reach a branch after its last ready, so it also reads each pull request's change just before it merges it, from the copy at the pull request's head, fetched first, away from the loop, and only then reads the pull request and asks for the merge: when the change adds, edits or removes a file under `.temet-work/`, it merges nothing and refuses the merge (`MergeRefused`) with the reason ready gives, naming each file, which sends the issue back to its author; when the code host names another head than the commit read, it merges nothing and tries again a minute later, reading the change again. The merge itself names the commit whose change was read (GitHub's `sha`, `glab mr merge --sha`), so a push that lands after that read, even after the pull request was read, merges nothing and the next try reads it. It merges only the head review judged, the one the daemon last read in review (`Issue::heads`): when the code host names another, it merges nothing and reports that head (`PullHead`), which takes the approval back. When that read ends, the merge is asked for only while the issue still merges and is not paused: a person who held the daemon, or moved the issue back, while the change was fetched gets nothing merged, and the loop asks for the merge again once it may. It answers `change`, `show` and `search`, and reads the project file and the change a ready or a merge checks, from one bare copy of each repository (no working tree, no build folder), kept under `copies/` beside the event log and shared by every reader: the first read clones it from the address the service gives, a read at the default branch's head or a pull request's head (the ref the service names) fetches that head first, and a read at a commit the copy holds fetches nothing. Those reads run as work the daemon puts on a thread of its pool, so the loop does not wait on a fetch. It answers `ci` from the checks its own read in review holds while the repository's channel is connected and they hold, and otherwise from the service: each check's state and each failing one's log, and asks for one pull request at the same moment share one call (`docs/commands.md`, "Reading code and CI"). While an issue merges, the main pipeline it waits on is read every 30 seconds, or, while the repository's channel is connected and it runs, when a delivery says the default branch or its CI changed and once after each reconnect |
| `github::codehost` | pull requests through GitHub's REST API with `github::rest`, in the daemon's process, and a repository's webhook channel through `github::channel`, where a delivery about a pull request, a review or CI names the pull requests to read, and a push to the default branch or CI that names none says to read each; with whether each is a draft, its branch and head commit, and every check run and status of its head commit, which a read with CI gives the part, merged with `squash` unless the `merge` setting says otherwise; for `ci`, each failing Actions job's log cut to the lines its failed steps wrote, by the steps' times, read once and kept in memory, the newest 64 up to 16 MB together; clones from `https://HOST/REPO.git` and reads a pull request's head at `refs/pull/N/head`; passes the contract against a fake of the API that answers with responses recorded from GitHub (`github::fixture::Pulls`) and, read only, against GitHub (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(github_passes_the_code_host)'`) |
| `gitlab::codehost` | merge requests through `glab` and its sign-in, with each one's source branch, merged with `--squash`, `--rebase` or neither; a pipeline reads as failed once a job that may not fail has failed; each job of a merge request's pipeline, with each failed job's log; clones from `https://HOST/REPO.git` and reads a merge request's head at `refs/merge-requests/N/head`; passes the contract on recorded output (`gitlab::fixture`) and, read only, against GitLab (`TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(gitlab)'`) |
| `store` | the `Store` trait the daemon's writer task commits to and starts from; a store keeps what each batch reports, so a daemon starts from the objects it loads (`World::from_loaded`) and gives the same world the events replay to; a commit that fails keeps none of its batches. Each event has a kind (`Event::kind`, the name of its variant) and a stream (`World::stream`: its issue, its project, or `global`), and a store numbers each stream's events from 1 with no gap. The kept events are read a page at a time after a cursor, of every kind or of some, and followed as they are committed. A claim on a stream belongs to one daemon at an epoch until it lapses, 60 s after it was taken or last renewed; a commit checks the claims its handle holds on the streams it writes (its events' and those whose rows its changes write, `Batch::owners`), and one another daemon has taken over writes nothing and names the claim; a commit that writes a stream another daemon holds, lapsed or not, writes nothing and names that daemon; and on a store several daemons share, a commit that writes a stream whose last number is not the one the daemon last applied writes nothing and names the stream as stale. `claim` takes only a free claim or one the daemon holds; `take_over` takes a lapsed one only as the daemon saw it, at the same epoch and lapse; `claims` lists every holder with the store's time; `claim_next` gives a daemon the first ready issue no other daemon holds, never waiting on another daemon's claim. Each kept event names the daemon that committed it, and a reader stops in front of an event its build cannot read (`Page::unread`). A store one daemon keeps alone (the event log) grants every claim. A load leaves out the plan and the review rounds of each done issue and says which it left out (`Loaded::held_out`), so a daemon starts with open work whole and done work in brief; `issue` reads one issue whole, for a command about a done issue (`temet-work issue`), and `contract::whole` reads them all. A reopen of a done issue removes what was left out, since the plan and rounds it had are not used again. `prune` lets go of what may go once its window has passed (`Retention`): the state changes of agents whose issue is done and last changed before it (`keep_agent_changes`), and the writes an outside client asked for that finished before it (`keep_writes`); the agents themselves, the issues and the events of every other kind stay. `import` puts a log's batches into a store that holds no event yet, all or none, and `figures` gives what `temet-work status` shows of the store. `store::history` builds an imported log's batches and checks a store against a replay of its own events (`verify`), counting what `prune` let go apart from what differs |
| `mike` | the `Sessions` contract and a fake. When a note with a Claude Code session id is first recorded, the world offers it as `Effect::Noted`; the part writes it on that session as one mike session note. On every `due` it lists the ended session steps whose session is unread (`World::sessions_to_read`) and those of done issues whose outcome is unsent (`World::outcomes_to_send`), both only on issues this daemon keeps the steps of, so a restarted daemon or a new claim holder carries on. A read runs 40 minutes after the step ended (`READ_AFTER_MS`), once mike can have judged the session; one that fails, or finds no verdict, is tried again 10 minutes, 1 hour and 6 hours later, and the last try keeps what it found or why it failed. A session mike does not hold is kept as missing at once. An outcome (`World::step_outcome`) is posted at once, with the same tries. Each read and post is reported as one event, `StepFeedback` or `StepOutcomeSent`, kept on the step without changing its version. At most 4 run at once, as work away from the loop; the tries are counted in memory. The part does nothing when no service is configured. The problem line `mike` says why the latest call failed until one succeeds. The service is the `inspect` crate (`inspect::mike`), turned on by the root feature `mike-inspect` and made when the daemon starts only while `MIKE_INSPECT_URL` is set |
| `notify` | the contract, a fake and contract tests. The host works out two kinds of message only while a part delivers them, and offers each as `Effect::Notify`: an issue's change of stage, from its stage before and after each event it applies, while a project names a `notify` setting, so several changes in one batch give several messages in order, and an issue first seen by a sync, or a replay of the log at start, gives none; and a decision recorded with `choose`. The records of "Notices" below reach the part another way: the writer hands the ones a batch began back to the loop once the batch is committed (`Input::Announce`), and the loop gives them to `Part::announce`, so a batch that is refused posts nothing even while another post is under way. The part queues one text for each address reference the notice goes to (the project's, or every distinct one for a record about no project), at most 100 per reference, and posts the first of each free reference at once, as one piece of work; a post that fails is tried again 10 s, a minute and five minutes later (`Due::next_ms`), then dropped with the problem line `notify`, which names the reference, never the address. A reference that cannot be read is dropped at once |
| `mirror` | the contract, a fake and contract tests. It answers `pull` with the service's page of one pull request at one head commit, and `repo` with the service's state of the repository and, as `pending`, the repository's writes that are not finished or finished in the last hour, from the world. A `write` is logged as `WriteAsked` before anything is sent; the part carries out each pending write from `due`, so one a restart cut off is carried on from the log. A try with no answer, and every write asked for before the process started, is looked for first (`Mirror::find`), and sent again only when nothing is found, up to three tries; of daemons sharing a database, only the global claim's holder carries writes out, and one that gains that claim starts the part afresh and sends nothing until 60 s after the last write asked before it (`crates/parts/mirror/src/global.rs`), past GitHub's 20 s limit on one request; a rate limit waits; a refusal fails it. It ends as `WriteDone` or `WriteFailed`. It follows each project's `webhook_channel` on the service that holds the project's repository (`docs/commands.md`, "Repositories for other clients") |
| `github::mirror` | a repository's state in TemeT's cache file's shape (`github::mirror::shape`, ported from temet-herdr's `src/github.rs`), read with ETags when a client asks and what it holds is over a minute old, or, while the channel is connected, when a delivery or a reconnect came; the linked branches through GraphQL only when the open issues or the branches changed; a pull request's page (its files, commits, reviews, comments, compare and failed jobs' lines) read once per head commit, with no ETag and kept in memory only, its check runs read again when a later read of the repository saw them change; issues made, labels and milestones set, and pull requests merged once each; a lost answer looked for by the token's user's issues since the write, or the pull request's merge; passes the mirror contract on a stand-in for GitHub |
| `jsonl` (`jsonl::store`) | the event log: one JSON line per event, numbered from 1; a commit writes its batches' lines and syncs once, and one that fails cuts the file back to where it began; a half-written last line is dropped on opening, a damaged earlier line is an error; a load replays the log into objects; one daemon holds the file locked. `temet-workd import` reads it (`Log::read`); it keeps everything, so its `prune` lets nothing go |
| `postgres` (`postgres::store`) | the schema `temet_work`: `events` (each with its transaction, stream, number in the stream, kind and body), `streams`, `claims`, and one table for each kind of object the core keeps, so a change to an issue rewrites the issue's row and neither its plan's nor its rounds'; facts that are one value or keyed by a project go in `facts`. A commit is one statement (`sql/commit.sql`) that locks the claims it writes under in key order, counts those still the daemon's, and writes the events, each stream's last number and each object's last version or removal only when all are; its notifications, one per stream, go after it in a short transaction of their own (`sql/notify.sql`), since one sent inside the commit made other writers wait out its flush to disk (`docs/findings/store-measurements.md`). A read after a cursor of (transaction, position) takes only events of transactions older than every one still open on the server, so it never passes an event that commits later; the follower reads after each notification that names a kind it follows, again after 50 ms doubling to 1 s while one is owed, and from its cursor after each connection, and after 30 s with no notification, when it also asks the listening connection for an answer (`SELECT 1`, at most 5 s) and opens another when none comes, so a connection the server dropped while the machine slept does not stop it: two statements per daemon every 30 idle seconds. Pools: two connections for commits and claims (5 s to get one, 5 s per statement and transaction), four for reads (3 s, 15 s, 15 s), and one of its own for each listener. Migrations are embedded, forward only, each in a transaction of its own that waits at most 1 s for a lock and lasts at most 5 s, checked against `migrations/CHECKSUMS`, and applied only by `migrate`; one that sorts before the newest applied is refused, and a daemon refuses to start on a database that lacks one its build has, naming it. A load is one read (`sql/load.sql`) of every row but the plans and rounds of done issues, which it counts instead; `sql/issue.sql` reads one issue's rows. Eval cases are in `case_projects` and `cases`; a load reads their meta and never a case's diff or text, which `sql/cases.sql` (a project's cases, with whether each has a diff and a text and whether its issue recorded review points) and `sql/case.sql` (one case whole, with its issue's plan, rounds, rulings and review notes) read. `import` runs in one transaction on a connection of its own, allowed 10 minutes per statement and 30 in all, and refuses a database that holds an event. `prune` deletes 1,000 rows a transaction until fewer go (`sql/prune_agent_changes.sql`, `sql/prune_writes.sql`) and notifies each stream it changed without a cursor, so followers ignore the notice. `figures` gives the round trip of one statement and the ten statements that took most time over the last hour, from `pg_stat_statements`, against a sample the writer takes every five minutes |
| `webhook` (`webhook::notify`) | reads the address from the reference at each post, posts `{"text": ...}` with `&`, `<` and `>` escaped, with a 10-second timeout and no redirects, on its own client; an error names the status or the kind of failure, never the address; passes the notify contract against a local listener |
| `temet-work`, the root package | the parts, the configuration (`docs/configuration.md`), `temet-workd`, which syncs GitHub issues, starts agents and answers commands on its socket after reading who sent each, and the `temet-work` command line (`docs/commands.md`) |

Areas (`docs/areas.md`) group projects that work together; stages 1 and 2 are built, so an
issue can change several repositories, with a work folder and a pull request in each,
merged in its plan's order.

## Who coordinates

The daemon does, in code; agents do only what needs judgement: refining, writing code,
reviewing and arbitrating. The core's `World::apply` takes one event and returns the
effects for the daemon to carry out; after every event it takes the next issue for refining
and starts an author on a ready issue when a work folder is free in every repository it
changes (on the issue's `machine`, when that setting names one) and the issues it depends
on are done. No agent starts, and no work folder is prepared, on a machine whose work disk
has less free space than its `disk_free_min` (`crates/world/src/disk.rs`); the issue is still
taken or placed. Placement does not depend on the latest reading. `World::missing`
asks for the start again once the machine has room.

TemeT's shepherd duties are split between the daemon and scheduled work.

| Duty | Where it runs |
|---|---|
| Survey issues and sessions | The daemon supplies the view and `temet-work status`. |
| Close finished tabs | `temet-work tidy` (#600). The `morning-cleanup` gallery entry in #599 schedules it. |
| Remind or replace a stalled session | The daemon applies the reminder and replacement rules below. |
| Ask a person a stalled agent's question | Dropped. The arbiter answers the agent (#530). |
| Adopt open pull requests and uncommitted work | Problems lists the pull request and branch or the machine and worktree when no issue holds it. A person decides what to do with the work. |
| Report | The `morning-report` gallery entry in #599. |
| Run a separate conversation with its own controls | Dropped with the shepherd. The arbiter handles judgement. There are no `[shepherd]` settings or `on`, `off` or `reply` commands for it. |

After recovery in each batch, the host takes observations from the parts once.
It matches a pull by code host, repository and number against an author's
`ready` record. Before `ready`, the source must match the branch assigned to
an author in that repository at launch. Changing the branch template later
leaves the assignment intact. A fork or a branch naming pattern alone is
insufficient. A paused issue or one being fixed still holds its pull. If the
author replaces it, the earlier open pull can appear under Problems. A
close clears the line until the daemon observes the pull open again.

The runner returns the state of the issue worktree and any old pool worktree
it handles in the preparation script, even if setup then fails. The host checks
the project, machine and path across slots, including pending preparations
and folders still in use by agents. Only text status adds the path to these
problem lines. Neither listing triggers a notice, a timer or a change to the work.

The runner keeps routine disk readings in memory. The project claimant checks fresh
readings for its own machine and machines with a current work folder for that project.
On entry below the floor, it records one `low_disk` change with the machine, free bytes
and limit. The project feed keeps the limit and transition time across restarts. Recovery
at or above the floor records an internal update that clears the low flag and keeps
the time so that an older sample cannot trigger another crossing.

`World::active_stages` lists the stages an issue is running, each with its name, kind
and round. `World::place` returns the first of these in dependency order.
A new or done issue has no place in the flow. Each stage starts in round 1.
On revision the target and its descendants get new executions. Other results
survive. A review stage counts its own rounds towards arbitration separately from
the execution number that distinguishes a new visit from an old one.
The producer's stage is recorded before its completion can trigger placement.
Events and stored issues retain the execution, seats, verdicts and result note
references. Replay of older logs follows the rules in force in the log, including
the switch at `LoopRulesChanged`.

`IssueFlowsEnabled` marks the change to issue stages in the log. It records the
project definitions already in use on open issues. An older checked list takes
effect at the next stage boundary. Older unchecked data stays readable.
Placement, review entry and command dispatch select the definition as part of
applying the event that starts the work. The issue row holds that selection.
Following the log and idle passes need no extra writes to select a stage.

`WorkflowRenamed` carries the validated names across a save. A revision uses the
old review's target and resolves it against the current list. If it was removed,
the search proceeds one level back at a time, in flow order within each level.
With no surviving predecessor the flow starts again. The affected executions
lose their results and take the current definitions as they reopen. A late
answer cannot fill a seat in a different execution.

Entry to merge selects the check for each repository. A daemon check belongs to
one issue, pull head and merge attempt. A move of the default branch invalidates
a pass. The code host reads the merge commit when the issue has commands to run
afterwards, including when a person merged.

`StageModelsKept` marks where an author at the end of its ladder began to keep its stage's or
experiment's model. A send-back logged before it goes back to the group's agent from any other
model or runtime, as it did then, so a replay gives the steps the store holds. A daemon records
it at its start, or in its first round after it takes the global stream over
(`Host::keep_stage_models`). On a shared database an older build cannot read it and pauses its
work until it is upgraded.

After `AfterMergeStagesEnabled`, the project queue selects one named stage at
each merge or settlement that leaves the runner free. Issues with matching next
stages share the newest commit they cover. Each keeps its own progress. The
runner and the core match the result to the commit and execution key. A failed
stage waits for a compatible run to pass. Replay before the marker retains the
original batch rules. Outstanding batches resume one command at a time in their
numbered worktrees.

When an author submits a worktree, the ready event carries the ordered jobs
for that submission. The issue claim owns the jobs. The runner executes one
at a time on the worktree machine, under the issue's build slot. A session
check precedes review entry. Each repository has its own submitted head.
One rebase pins all sibling review checks to the same commit before the bug
test and reviewer starts. A later push invalidates the check results for
that repository until the new commit passes. The code host keeps reading the pull requests.
It ignores a pre-rebase head while waiting for the pushed commit. The job's
sequence number prevents an earlier completion from releasing a later
review. A command failure counts towards escalation. A conflict keeps the
round and sends a single point to the author. An older ready event carries
no jobs, so replay cannot introduce a rebase on a historical submission.

The host admits sessions and project commands separately (`crates/world/src/capacity.rs`).
Each live agent occupies a session until it ends. The host retains a place for a deferred
start or command until the part settles. In a shared store the work's claimant requests
a place and the global claimant grants it. Only a matching request and grant authorize
a limited start. A grant ceases to count when the owner releases the request. Both
are stored as facts. `MachineSet` records the limits and accepted projects.
The project setting `worktree_cap` counts distinct issues holding worktrees of each
repository at folder assignment, independently of the lifetime of their sessions.

A review round of an issue whose plan names a bug test waits on the bug test
(`World::bug_test_due`, `crates/world/src/tests_changed.rs`): the ready or the pushed head that
starts the round asks for `RunBugTest`, `World::waits_for_bug_test` drops the round's start
in the same two places as `waits_for_slot`, and `World::missing` asks for the run again
until `BugTestRan` for that round arrives. The round starts whatever it found, at
`BugTestRan`, while CI may still run. The test runs in a command slot on the first work folder's machine.
The ready check also reads each repository's added and removed lines and changed files
with `git diff --numstat -z -M`, counting binary files without line counts. The reviewer's
brief and `ReviewFinished` carry those sizes. At the verdict, the socket requests
`Effect::ReadOpened`; the runner executes the reviewer's session-reading program once with
`--opened --since MS`, with a ten-second limit, away from the loop. `Harness::opened` is
an in-process method whose default returns unread, including for bridge runtimes. Claude's
reader lists Read tool paths and `temet-work show` paths. The event and round keep at most
100 paths and the duration until the verdict. A missing or failed read records unread
and the verdict proceeds. With no reviewer session no reader runs. A round's first reviewer
start or delivered brief supplies its persisted start time; a replacement session uses
its later start when reading and measuring that verdict. A pushed head clears the ready
size to unread. The completed read checks the review and head again before applying its
verdict, so an intervening push or verdict cannot apply a stale result.

A review between planning and the first worktree session runs in the readers
folder. Each reviewer gets its own instructions and the completed plan's result
note. All seats can start together. Every seat must approve before work proceeds.
Planning, plan review and arbitration can run with open dependencies. They need
no build slot, worktree, bug test, pull request or CI. Dependencies gate preparation
and author start on every visit to the worktree stage.

A revision below the stage's round limit goes to its `on_revise` target. A dispute
or a block at the limit starts that stage's arbiter. A final FIX sends only the
upheld points to the same target. The ruling stands through that fix, so the
reviewers do not run again for it. A code change still waits for CI.

From an issue's second send-back to its author on (a review's block, a failed CI run, a
ruling or a person's overturn; never a conflict or a refused merge), its author steps up a
ladder kept in the core (`crates/world/src/escalate.rs`): its effort, one step along its
runtime's efforts up to `effort_cap`, then the agent its agent's `escalate_to` names, which
may run another runtime. A value a person set for the issue holds, and where the ladder ends
nothing changes. The step is kept on the issue as `World::apply` takes the event that sent it
back, so a replay takes the same steps, and `World::chosen` reads the last one when it starts
an author. A running author cannot change what it runs, so the step stops it instead of
telling it the fix; that end uses no start, and a fresh author starts as the step says once it
has ended (`docs/settings.md`, "Escalation"). After every batch the daemon also starts any agent an issue needs and does not have: one
whose session ended, or one it decided on and did not start before it stopped. After three
agents of one role have ended on one issue while it waited on them, it stops and lists the
issue as a problem. An agent whose program was lost, as on a reboot, does not count toward
those three. Such ends count separately, up to three times `starts` (nine by default), so a
program lost at the same point every run, as to an out-of-memory kill, is not started forever:
after that many the daemon stops starting that role and lists the issue as a problem with a line
of its own that says their programs were lost. Like the three, a lost end counts only while the
issue waited on the agent.

An agent replacing a lost session resumes it when possible (`World::resume_of`).
An author or reviewer that ended between rounds also resumes for the next fix or review.
A code reviewer's session also resumes in a later execution of its stage and seat
(`World::carries_over`): one that gave no verdict, as when a failed check interrupted it, or
one whose stage's latest review approved. After a block the next reviewer starts fresh.
While such a session still runs, its seat's start waits for it to end
(`World::reviewer_stopping`), and `World::missing` asks for the stop and then the start.
The launch keeps the prior agent and session id (`Launch::resume`), on the same machine,
in the same work folder or readers' folder, with the same runtime and model. Its first
prompt is the fixes or next round a running agent would hear; otherwise it says to
continue the interrupted work. A person's stop, move, unassignment or send to a refiner,
a stop after the last reminder, and a renewed context all require a fresh session.
An agent whose terminal never ran is passed over unless it was itself a failed resume.
A resumed session that ends again within five minutes of starting is not resumed again
(`RESUME_LOST_WITHIN_MS`). The harness part turns the launch into the fresh
program, as always, and, when the runtime resumes sessions, the program that resumes it and the
check that must pass first (`ResumeRun::Try`): `claude --resume ID --permission-mode P [--model
M] [--effort E] MESSAGE`, `codex resume <permission flags> [--model M] [-c
model_reasoning_effort=E] -c tui.terminal_title=… ID MESSAGE`, or `agy <permission flags>
[--model M] [--effort E] --settings JSON --conversation ID --prompt-interactive MESSAGE`. New and resumed Codex sessions
show the thread title, project name and run state in the terminal title. The title stays
still while the agent works. Gemini CLI and opencode resume
nothing by id, and their agents start fresh (`ResumeRun::Skipped`). The runner part runs the check, `temet-work
has-session RUNTIME FOLDER ID`, on the agent's machine after the trust step, and starts the
resumed program when it passes and the fresh one when it does not, in the same piece of work; it
reports `SessionResumed` or `SessionNotResumed` with the reason. A resumed terminal that is gone
before it has shown any work, as when the runtime finds no such session, is reported as not
started (`AgentNotStarted`), so the next start is fresh and the end counts toward no limit. A
resumed agent is a new agent, with its own id and secret, under the lost one's session id; a
loss of it counts toward the lost limit like any other. Claude Code is given its session id at
the start; Codex is not, so the runner part logs the id its reader finds in the agent's rollout
once (`SessionFound`), and a Codex agent lost before that starts fresh. Antigravity CLI is not
given one either, and opens a new conversation for an id it does not have and another folder's
without asking. Its status line (`agy::harness::statusline`) keeps a record of each
conversation's folder and the digest of its launch's secret. The daemon logs that digest with the
start (`AgentStarted`), so the id is found from the one record with the launch's digest, also after
a daemon restart. With no such record, or two, the next start is fresh (`Fresh::NoSession`). The check
passes only when the record names the agent's folder and the conversation's file is there.

The first agent of a stage with `continues` carries on another stage's session
(`crates/world/src/continues.rs`). `World::resume_of` asks for it when the stage has no
session of its own in this execution. The named stage's newest session must have run the
same program, model, effort, account and variant on the same machine, in a checkout of the
same repository, and have ended. While it still runs, the start waits for it
(`World::waits_for_continued`), as a reviewer's does. `Launch::continues` then names the
stage, the folder that session ran in and `fresh_at`. The runtime makes the program
(`Warm::continue_program`): Claude Code copies the session as it copies a warm one, with
the message as its last argument. The check is `temet-work has-session` in the earlier
session's folder, with `--too-large`, so the size is read on the machine that holds the
transcript. When the check fails, the runner starts the fresh program. A runtime without
`Warm`, and an extension, starts fresh too. The runner reports `SessionResumed` with the
copy's id. Nothing else is recorded: an agent continued a
stage when the agent it resumed from has another role (`World::continued_from`). The usage
of the copy counts from its own start, as a fork's does (`World::forked_ms`).

A fresh agent can start as a fork of its stage's warm session (`crates/world/src/warm.rs`). The
warm session is an object on the project's stream, run in a labelled terminal with no agent. The
loop asks for one (`Effect::Warm`) when a stage has had none, when a person asked, and when a
launch attempt shows that an agent of the stage started fresh after the last one went cold or
failed. Expiry is compared with the clock when an agent starts, so no timer runs for it. The
harness part supplies the program through a trait of its own beside `Harness`
(`harness::Warm`), so the harness contract and its schema are unchanged. The runner part
(`crates/parts/runner/src/warm.rs`) prepares the readers' folder, checks again that the session is
still wanted as it was asked for, starts the terminal, stops it once its turn ends and reports
each step as `WarmChanged`. A reply or an update for any session but the stage's current one
changes nothing. A failed stop is tried again with the runner's growing wait.

`World::warm_fork` names the session in `Launch::fork` when it matches the launch. The harness part
adds the fork program and the check that its transcript is there (`ResumeRun::Fork`). The runner
runs the check, starts the fork or the fresh program, and types the same first prompt into
either. It reports `SessionForked` or `SessionNotForked`. The second, or a fork whose terminal
never ran, takes the warm session out of use.

That failure is an event on the issue's stream, and the warm session's row is the project's. The
issue's daemon therefore keeps the failure in a fact of its own (`World::fork_failures`), which a
load always reads, also when the issue is done and its ended agents are left out. Each time a
host takes a loaded world, at a start and after a failed commit, `World::settle_forks` applies the
kept failures to the ready sessions they name before any event is handled. It replays no event.
The project's holder writes the changed row with its next commit.

A `tell` records `MessageSent` on the issue. A Claude Code agent of the refiner, author,
reviewer or arbiter role starts with a `PostToolBatch` hook (`temet-work hook claude`,
`crates/services/claude/src/harness/hook.rs`): after each batch of tool calls it sends the
daemon one `Hear`, which answers with the agent's waiting messages, oldest first, up to
9,000 bytes of text, and records nothing. The hook prints them as `additionalContext` for the
next model request and, once the text is written and flushed, sends `Heard` with the
messages' numbers, which records `MessageHeard` for each one still waiting. A lost or failed
`Heard` leaves the messages unheard, so the next `Hear` hands them out again or the runner
types them. The hook prints nothing inside a subagent, with no waiting message, or when the
daemon cannot be reached. Otherwise the runner queues the message until the recipient's turn
ends and records `MessageHeard`, and drops a queued message the world already records as
heard; a failed resume records `MessageNotHeard`.
After each batch the core retries deliveries that have not been recorded, including
after a daemon restart. A delivery to a role with no running agent resumes its last
session with the pending messages. It never falls back to a fresh session that has
none of that role's context. The refiner is still stopped after its plan; a question
can bring its session back temporarily. Such an agent is marked `called`, consumes no
start when it ends, and is stopped after answering with no message left to hear.
A message changes no stage. Reminders pause while a teammate works on an unanswered
message, without changing crash retry accounting.

An unanswered question keeps its arbiter needed while the issue is being refined,
ready for an author, or worked on. The arbiter stays alive through a usage-limit wait;
an end while the question is open counts toward the usual start limit. A ruling ends
that need, and an issue closed or moved by a person still stops its earlier agents.

The daemon also asks again for a merge that was lost; the code-host part does not repeat a merge
already done or running. An agent its
issue waits on that sits idle is reminded after ten minutes and again after twenty, and its session
is due to stop after thirty so a fresh one can take over.

Before an automatic stop, the runner checks the author's work folders together on the
author's machine. It uses local Git data, including the remote-tracking branch for the
pull request. If files need committing, a merge or rebase is unfinished, or commits
need pushing, the runner asks the author once to commit and push. It waits up to
`unpushed_wait` minutes (30 by default). A matching pull request head can confirm the
push for a clean checkout. Otherwise the runner checks again only when the author
finishes a turn. A person's `temet-work stop` skips the check and any remaining wait.

An agent counts as idle for these reminders and
the stop only once it is past starting: its terminal has reported working or an error, or its
runner reports a finished turn (herdr-core's `turn` of one or more, which outlives a daemon
restart). herdr-core can report a working session idle at turn 0 and never report it working
(`docs/findings/herdr-core.md`, "How agent state shows up"). Until then the agent is held as
starting for three times `remind_after` (thirty minutes by default), timed from the first
update that showed it idle, and is then listed under Problems as never reported working. It is neither
reminded nor stopped, before or after that: the daemon cannot tell it working from stuck, so a
person reading the line decides. `temet-work status` still shows it idle. Once it reports working
or a finished turn its count starts again, so an agent that worked and then went idle is reminded
ten minutes after it went idle, and the line goes, as it does when the agent ends or its issue
stops waiting on it. An agent whose runner has reported nothing since the daemon started, as just
after a restart, is timed by its state on record. An agent last seen working whose runner can
no longer tell its state, as a tmux screen the runner does not know, or herdr-core after a
restart with no state for the terminal yet, shows `unknown` (`AgentState::Unknown`), never
working; an agent in any other state keeps it. Nothing is typed into an unknown agent, it is
neither reminded nor stopped, and once it has been unknown for three times `remind_after`,
timed from when its state word last changed, it is listed under Problems. A stop that fails, as when the terminal
service cannot be reached or a request times out, is tried again after one minute, doubling after each failure up to thirty minutes, with no further reminder, and is listed under Problems while it keeps failing; no fresh
agent starts while the old one runs. A stop answered with the terminal gone or unknown ends the
agent. Before that stop the runner part reads the latest status its runner holds for the agent's
terminal: when the runner already reports the program lost, as when the loss arrived after the
poll read its updates, the agent ends as lost and its terminal is still stopped. That status is
read again after a stop answered gone or unknown, which catches a loss the stop's own call brought
in from a herdr-core that restarted, and not after a stop that worked, whose kill caused any loss.
Only a loss the daemon did not cause ends an agent as lost. Once a refused stop may have reached
the runner, which may have carried out the kill before refusing (herdr-core's `rm` timing out, or
finding the terminal still live), a later report of the program lost, in a poll or before a retry,
is an ordinary end that uses a start. A refusal that sent nothing, such as a socket that refuses
the connection, leaves a later loss lost, unless an earlier try may have reached the runner. While the daemon has no terminal for an agent, as before its runner has reported any after a
restart, the agent is not ended either. Between tries an agent in a turn, at a prompt or waiting on
a limit, or one its issue no longer waits on, is not stopped, and the rules below say whether its
count is kept; the problem goes when the stop works or the count is dropped. An agent whose turn
ends in an error, such as a usage limit, is listed under Problems with the line its turn ended on:
the terminal's status message, or else the line on its screen that names the error, read once. When
that line names a usage limit (it says `limit` or `quota`, and not of the context or a disk), the
runtime and configured account name are paused across machines (`crates/world/src/quota.rs`).
Default sign-ins share one identity per runtime; the same credentials must use the same account name everywhere.
Other named accounts remain available. Starts, reminders and queued messages on the paused
account wait. Existing sessions are kept. After 15 minutes the global stream admits one
recovery turn, preferring an existing session still needed by its work. Only that session is
sent `continue`; when none remains, one eligible launch is admitted. A successful recovery
turn clears the pause, including a completed first turn reported before any working status
was seen.

A long recovery turn can clear the pause before it ends
(`crates/parts/runner/src/quota_turn.rs`). Runners report a status only when it changes, so
once the part has seen the turn working for 3 minutes it reads the terminal's status
(`Runner::status`). The pause ends (`QuotaTurnRan`) when the answer is working with the
count of finished turns the turn began with, the runner's updates are coming in and none
of that terminal is waiting. An answer that says anything else, or an error, keeps the pause,
and the part reads again a minute later, then after twice as long each time, up to 30
minutes. The clock is in the memory of the daemon that looks after the agent. It starts
again, and the answer of a running read is dropped, when the runner's updates stop, when it
lists its terminals in full again, when the terminal reports another turn and when the
daemon restarts. herdr-core is asked with `terminal.get`. For an agent on another machine
`hc get` runs on that machine, and its answer counts only for a terminal with the same agent
and log labels. A machine that cannot be reached, or has no `hc` on the `PATH` herdr-core
runs programs with, leaves the pause until the turn ends. tmux reads the screen again. A bridged
runner answers `runner.status`.

A recovery that ends on a limit waits 30 minutes, then 60, then 2 hours each time. One
that ends in any other way says nothing about the quota and does not lengthen these waits: the
next attempt may start a minute after a session that ended, as when its start failed, and 15
minutes after another error. `QuotaProbe` and the pause carry `limit_only` for an attempt
selected under this rule. An attempt an older log selected has no such field, and any failure
of it lengthens the wait, so a replay gives the waits that log's daemon kept. A pause whose time is over, with no work waiting for the
account, is not listed under Problems.
The cooldown, selected probe and whether it was sent survive a restart. While a sent
probe has no result, Problems shows `probe outcome unknown` with the agent and machine.
The account stays paused if that machine goes offline, also after the turn was reported
working. Another runner's terminal
list cannot establish that the turn ended. A runner can confirm the end explicitly or
report the terminal missing after it previously saw it. A confirmed end without success
lets another attempt start a minute later, on any machine.

Other sessions' errors do not extend the wait or admit more probes. The reset time
printed by the runtime is not parsed. The migration seeds account pauses from sessions
already at a usage limit. The store keeps the transaction number of the last event
before launch accounting began. Verification replays through that transaction, starts
with no launch attempts and the latest limited session's wait for each account, then
replays subsequent attempts and probes normally. The migration checks that the
ledger entry and the constraint it installed share a transaction. If a restore or
rewrite lost that evidence, verification reports the unknown boundary. The migration
leaves existing attempts, waits and pending probes unchanged.
An error that is not a usage limit on an available account is treated as idle: reminded,
then stopped.
A reminder starts a turn, which may end on the same error, or on another. When the daemon saw that turn working for at least `remind_after` (ten minutes by
default) before the error came back, the turn counts as recovery and a new count starts at that
error. A shorter turn counts toward the stop: the next reminder or the stop is still timed from
the last reminder. The count also starts again when such a turn ends between turns, when the
agent stops at a prompt or on a usage limit, when it ends, and when its issue stops
waiting on it. A code reviewer starts at its round's ready, while CI runs on the change, once the
rebase, the stage's `check` and the bug test that apply have ended
(`Issue::code_review_open`, `World::review_due`). The merge needs both its approve and passing
checks. Red CI, before or after the verdict, goes back to the author in the same round, and the
next ready asks for the review again. A commit pushed to a pull request while
its issue is in review, by the author answering a reviewer's point or by anyone else, keeps the
round (`Event::PullHead`): CI runs on the new head as at the
round's start, and the running reviewer is told at once
what changed since the head it last heard of (`Issue::revised_from`); a verdict before
that is refused. CI failing on such a commit before the reviewer was told of it goes to the
author as a fix, and the issue stays in review with the author waited on (`Issue::fixing_in_review`) until it pushes again; it counts
as a send-back and steps the author up the ladder as one. A commit pushed after the approval,
which the merge's read finds, takes the approval back in the same round. An approve counts for the commit it
was given on: the round's record keeps each repository's pull request and head (`Review::heads`), and
`Issue::approved_at` gives those of the stage's latest review when it approved, without a pull request
replaced since. The next review of the stage gets the patch since them although the round is the same,
and a resumed reviewer that gave that approve is told both commits and to read only what came after. A
round stored by a build that kept no heads loads without them, and its reviewer reads the whole change.
A replay derives the heads of such a round from the events, so `temet-workd verify` accepts a stored
round that differs only in having none; a round with other heads, or any other difference, is
reported. An approved seat gets no reminder or
replacement. Each start, brief and verdict belongs to a particular execution and
seat. An old reviewer cannot answer for its successor. A refiner
stops once its plan is in and an arbiter once its ruling is in. The arbiter also stops when its
issue goes back to the author by a failed check, a conflict, a refused merge, a person's
overturn or a pull request a person closed, so a later arbitration on the issue starts a fresh
arbiter that hears that dispute. A pull request a person closed stops a running reviewer too, at
whatever stage the close is found, since a next round's message would not name the one that
replaces it; that reviewer ends while the issue is being fixed, so it does not count against
`starts`.
No second arbiter starts as long as one whose stop failed still runs. The daemon asks again each
round to stop one that has ruled, since nothing reminds it, and starts a fresh one once it has
ended. An approval by ruling is not replaced while the checks run. The author and reviewer stop once the issue's last pull request merges.

Three consecutive turns ending in errors that are not usage limits, across at least two issues
on one account, mark that account failing (`crates/world/src/outage.rs`). A successful turn
on any agent on that account clears the streak and the mark. Duplicate error readings and
working updates are not completed turns. While failing, the account starts no agent and
ends on it consume neither ordinary nor lost-program starts. Problems names the account
and the last failed turn's error line. Errors confined to one issue keep its existing limit.

After the last failed turn's `remind_after`, read at that agent's scope and role, the global
stream records one eligible issue and role (or investigator group) as the recovery attempt
(`AccountProbe`). Naming the attempt keeps daemons sharing the account from each starting
one. Its start, failures and successful turn determine what happens next through the existing
agent events. A failed attempt waits another `remind_after`; one that ends before reporting
success also waits again. An admitted issue that no longer needs the agent is replaced by
another eligible issue. Account health, the cooldown and the admitted attempt are kept in
the store and rebuilt by replay. Outages do not change which account an agent chooses.

Every fresh start and resume passes the same final gate in the host, after its program is
prepared. It rechecks the daemon's claim, current role demand, existing live sessions,
quota pause and launch history. `crates/model/src/lifecycle.rs` supplies role demand to
launch, waiting and cleanup decisions, including an arbiter answering an open question
while an issue is being refined.

Each issue and role, or group and role for group work, may attempt three launches in a
rolling 15 minutes. The gate also stops launches once its recorded history contains 30
starts in a minute on a machine or account. Those aggregate counts include followed
starts from other daemons; simultaneous starts on different issue claims may exceed that
aggregate threshold before the events arrive. The per-issue limit is serialized by the
issue claim. A cancelled, failed, resumed or completed launch spends an attempt regardless
of whether it consumes the existing work-failure budget. The ledger is persisted before
terminal I/O. One unresolved start or cancellation holds the work's launch slot through
restarts. A confirmed start, failed unsent start, successful stop or terminal inventory
reconciliation releases it. A late terminal for an ended agent is stopped.

Failed terminal starts, folder preparation, switch-back and worktree removal also wait one minute, then double the wait after each consecutive failure, capped at thirty minutes. A successful operation clears its failure count. Problems names the operation, failure count and next attempt time; preparing a folder also names its issue. These counters are in memory and reset when the daemon restarts.

Periodic usage, account-limit and disk read errors also back off from one minute to thirty minutes; failed sign-in checks back off from ten to thirty minutes. Each exposes its last error, consecutive count and next attempt time under Problems. A successful read restores the normal cadence. These retry counters stay in memory.

Any stop the loop asks for that fails, such as the author's and reviewer's after the merge, an
agent's on an issue closed in its tracker or a refiner's once its plan is in, is tried again by the
runner part after one minute, doubling after each failure up to thirty minutes. It is tried until it works or the runner answers that
the terminal is gone or unknown, and the agent is then reported ended. As at the stop after a last
reminder, a loss reported once a refused try may have reached the runner is an ordinary end. The
tries stop when the agent's issue waits on it again, as on a reviewer whose stop failed after a
pull request was closed and that has since heard the next round: the loop has put it back to work.
When the loop asks for the same stop before the retry is due, the answer is the last try's reason
and nothing is tried. While the stop fails, Problems lists `stop AGENT`, with the reason the runner
part gave the last time the loop asked for that stop. The loop asks again after each batch for an agent
whose step is over for good (below), so for such an agent the reason is the latest try's. For any
other, such as a reviewer stopped for a closed pull request while its issue is being fixed, it
stays the reason of the first try while the runner part keeps trying with increasing delays. The line goes
once the agent has ended, whatever ended it.

A replay at start drops effects, so a stop that failed or was lost to a restart is asked for again:
after each batch the daemon asks to stop every running agent whose step is over for good. That is any
agent on an issue that is done, or back to new or ready after a reopen in the tracker or a
person's move; any agent started before a person last moved its
issue (`temet-work move`, `docs/commands.md`) or sent it to a refiner (`temet-work refine
--send`, kept as a move to refining), whatever stage the issue has reached since, so a fresh
agent takes its role and the runner part sends only the request to commit and push; any but the refiner
on an issue being refined; a refiner whose
issue's plan is in; an author whose issue holds other folders than the ones it held, as after a
reopen in the tracker while that author's stop kept failing; and an investigator whose
investigation has ended. It asks on a paused issue too, since a stop starts no work. Nothing waits on such an agent:
it is not reminded, and its end does not count against `starts`. It asks for none an issue still
needs: its author or reviewer while it is in review, being fixed or merging, its refiner while it
is refining, and the investigator of a running investigation. An author holds its issue's work
folders, one in each repository the issue changes. A merge or a close in the tracker takes them
from the issue, and no author is placed in one while an agent that held it still runs, since that
session may still change the folder. Either one also owes a main folder among them that was
prepared for the issue (`Folder::switch_back`) a switch back to its default branch, so the next
issue does not wait on the finished one's branch: a person who merges the pull request on the code
host closes the issue through the tracker, not the loop's merge. A main folder the issue held but
never had prepared, as while its preparation waited on the person's own branch, is not switched:
no author of the issue ran there. The switch back is asked for only once no agent that held the
folder runs, never in the batch that stops a running author, so the branch is not switched under a
session that may still edit and push. It stays owed until the runner part reports it ran
(`Event::SwitchBackFinished`, also when it left a folder with uncommitted files where it was), and
after each batch the daemon asks for it again; until then no author is given the folder or its
path. A main folder that leaves the configuration, or moves, before its switch back drops it: the
switch back is there for a next author, and none will start at that place.

Once an issue releases its worktree and the last agent leaves, or an unused
author folder leaves the configuration, the runner asks Git to remove it without
force. If Git refuses because of modified or untracked files, the runner leaves
the worktree on disk and reports `WorktreeLeft`. This frees the slot and ends
retries for that path. A clean worktree is removed (`WorktreeRemoved`).
Until either event arrives the daemon asks for the removal after each batch,
as it does a stop, since the one asked for may have failed or been lost to a restart. Until then no
author is given the folder or its path, even when the configuration lists it again, so a new
preparation of that path never races the removal on the checkout's lock; listed again, it is free
once the removal is in, and its next preparation makes the worktree anew. The removal stops being
asked for when it can never be done: once the configuration no longer lists the worktree's project
the folder goes, and a removal that fails while the configuration lists no work folder on its
machine, which may be retired, is given up by the runner part (`Event::WorktreeLeft`) and the folder
goes. The runner part decides the second, after a failure, because the configuration names machines
only through their folders and removes the old ones before it adds the new, so a machine can look
unlisted for a moment while a file is applied. Both the preparation and the removal
tell a worktree of the checkout (its git common folder the checkout's own) from anything else at
its path: a worktree of a clone deleted and cloned again in place, a plain folder or another
repository. The preparation removes anything else and makes the worktree again; the removal
removes it as a folder. A folder is removed only where its path lies under the daemon's worktrees
folder once resolved, with no trailing slash and no symbolic link, and a project id is a plain
name, so `<worktrees>/<project>/<n>` stays inside that folder. A failed removal or switch back is
listed under Problems only while it is still asked for. A refiner, reviewer, arbiter or investigator holds no folder.
It runs on the agent's machine in a folder for its project. On a machine that has a checkout of
the project, the folder is one detached git worktree of that checkout, `readers` in the
checkout's worktrees folder (`World::readers_folder`), shared by all the project's readers
there. The core decides this (`World::checkout_on`, `World::readers_checkout`): the machine has
a checkout when the configuration gives the project a worktree folder or a main folder there.
Before each reader starts, the runner part makes the worktree when it is missing (replacing a
plain folder left from before) and puts it at the default branch's head with the same script as
an author's worktree, under the same lock of the checkout; the script keeps the worktrees folder
out of the checkout's `git status`. Nobody builds in it. On a machine with no checkout the
folder is empty, `readers/PROJECT` beside the event log, made with `mkdir -p`. No author is given it, and it holds no build slot. Such an agent
never waits for a work folder. An author holds its issue's folders all through review, so a
reviewer that waited for a free one would never start.

Each time a worktree is prepared, an author's or the readers', the script copies in the
checkout's instruction files that git ignores in the worktree (through `.gitignore` or
`.git/info/exclude`) and neither folder tracks: `CLAUDE.md`, `CLAUDE.local.md` and `AGENTS.md`
at the top, and the files under `.claude/rules`, `.claude/agents`, `.claude/skills` and
`.claude/commands`. A worktree made from git alone would not have them. The ignore check runs in
the worktree, so a file the checkout leaves untracked, or ignores only through an uncommitted
`.gitignore` line, is not copied, and no copy shows as untracked in a worktree. A tracked file is
never written. A copy whose file the checkout no longer has, or the worktree no longer ignores, is
removed: the worktree's own git folder lists what was copied. Settings, hooks and every other
file under `.claude` stay out.

The folder is refreshed before every reader starts, whether other readers run in it or not.
Readers run no git command that changes it, so a refresh under them only moves its files to a
newer head. While another reader of the project runs there (the core says so,
`World::readers_checkout`), the refresh removes nothing, leaves a folder that is not a worktree
of the checkout as it stands, and on failure the reader starts in the folder as it stands with
no failure recorded; a folder missing at the place is made. So a live reader from before the
readers' folder moved into the checkout keeps running in the old `readers/PROJECT` until it
ends, and the next reader to start with none running there removes it (a worktree with
`git worktree remove`, else as a folder under `readers/`); a failed removal is listed under
Problems and does not stop the reader. With no other reader there, a failed refresh holds back that machine's
readers of that checkout only, for the same growing delay as a failed work folder preparation. Once the configuration lists no folder in a
checkout of the project on a machine and no reader runs in the project's readers' worktree
there, the core asks for the removal of the readers' worktree inside that checkout
(`Effect::RemoveReaders`), which the runner does with the worktree removal script, also when
another checkout of the project is listed there.

A group has no coordinator agent: in the research fleet the standing seat waited 25 of its 28
minutes, and in mike's larger runs such seats were where the token and turn costs came from
(`docs/findings/fleet-run.md`, `docs/findings/mike-fleets.md`).

A group takes for refining, and starts authors on, only issues its milestones, projects and
areas cover. Whether an issue it took is still covered is worked out from the issue and the group
each time and is not stored, so a log replays to the same state. An issue that leaves its group's
scope before any of its pull requests merged is paused (`World::paused`): `World::apply` drops the
effects that would start an agent, send a fix, start or announce a review round, or ask for a
merge, `World::missing` returns nothing for it, and `World::waiting_on` is false for an author
that has not heard its fixes, so it is not reminded into working. Agents already working finish
their step, since stopping one mid-turn throws away a plan half written or edits not yet
committed, and a milestone move is often undone. The issue keeps its folders and its idle author.
A paused ready issue goes to another group that covers it, since it holds no agent or folder; a
paused refining issue whose refiner has stopped goes back to new, so it holds no refining slot.
An issue with a pull request merged still merges the rest: stopping between repositories
would leave main branches that do not match. When the issue is covered again, `World::missing` starts or tells the
agent its stage needs, or asks for the merge.

A person can hold the daemon (`temet-work hold`, or `temet-workd --hold` at start) and
resume it (`docs/commands.md`, "Holding the daemon"). The hold is an event, so a restart
keeps it. While it holds, `World::place_agents` takes no issue and places no author, no
investigation starts, every issue with nothing merged is paused as one out of scope is
(`World::paused`), and nothing waits on an investigator or an agent of a paused issue
(`World::waiting_on`): no reminder is typed into its terminal and no idle session is
stopped, since the person may be talking to it there, and the runner part keeps any
message about a paused issue until it is no longer paused. Agents at work finish their
turn, for the reason above, and an issue with a pull request merged is not paused: it
merges the rest and is closed.

A person can also stop one agent (`temet-work stop AGENT`) and let its issue go on
(`temet-work start ISSUE`; `docs/commands.md`, "Stopping one agent"). Each is an event, so a
restart keeps it. The stop asks the runner part to stop the agent's terminal, which it
retries with increasing delays after a failure, as it does the loop's own stops; the loop asks
again after each batch until the agent ends, after the start too. Nothing waits on the agent
(`World::waiting_on`), so its end uses no start, and nothing is typed into it. Until a person
starts its issue, `World::apply` drops any effect that would start an agent on the issue, and
`World::missing` and `World::place_agents` start none, whatever the role; an effect that would tell
a stopped agent something is dropped too. The issue's other agents carry on, and its merge
goes ahead, for the reason above. A stopped investigator's investigation ends
with its session, as any does.

A person can move a running refiner, reviewer or arbiter onto another issue of its group and
project whose stage needs that role (`temet-work assign`), and take any agent but an
investigator off its issue (`temet-work unassign`; `docs/commands.md`, "Assigning an agent").
Each is an event, and the rule both check is `World::assignment` in `crates/world/src/assign.rs`,
which the view's `assignable` lists use too. An unassigned agent keeps its issue in the record,
for its stop, but no longer works on it: `World::running` and the step checks skip it,
`World::waiting_on` is false for it, each batch asks for its stop, and no fresh agent of its
role starts on the issue until it has ended. A moved agent works on its new issue at once. The
runner part sends it that issue's brief when its turn ends and reports the arrival as
`Briefed`; until then each batch asks for the brief again, so a restart does not lose it.

When a group's work queue runs short, the daemon starts one investigator for it. It holds no
work folder and runs in the daemon's empty folder for the group's first repository. It reads
the group's projects and files the next issues through `temet-work file`
(`docs/configuration.md`). The daemon counts the queue, keeps to one investigator per group
and waits `investigate_every` between investigations; the clock comes into the core as the
time `Host::advance` takes, and the loop is called when the next one may start (`World::investigation_due_ms`), and each investigation's start and end times are on its events.

A group that does `analyse` runs an analyst in the same way, one at a time per group
(`crates/core/src/offering.rs`), but in an empty folder of its own, `analyst-GROUP` beside the
readers' folders, which never becomes a checkout (`World::analyst_place`). Once a
day the daemon folds the stored log into step scores off its loop, as `scores` does, and hands
the core the trend read (`trend::read`, logged as `TrendsRead`); the core finds the score
groups that fell and starts an analysis on the worst of them, or on the worst score group once
`analyse_every` days have passed (`offering::analysis_events`, `World::analysis_due_ms`). It holds
each analysis to `analyst_budget` from its agents' readings, so it starts one only on a
runtime whose part reports a running cost. The analyst's `offer` becomes an `Offering`, and
`offering::offering_events` moves every offering through its gates from state, whatever its
change: replays of the working set and the holdout (`Effect::Replay`), then an experiment, an
agent variant or the corpus variant `offering-N` that `World::variant_named` reads from the
offering. The core's `stagetext` puts together what each stage of a workflow tells a session and
`stagecheck` finds the conflicts between the stages; the root package's stage check part
(`src/stagecheck.rs`) carries out `Effect::CheckStages` before any replay, and `temet-work brief`
(`src/briefs.rs`) prints the same texts. The root package's replays part (`src/offering_replay.rs`) carries out each replay
as a child process, a person's `temet-work replay --json` asked for by `gate:offering-N`, and
the core turns its report into the offering's event (`offering::replay_event`), judged on the
stage's first replay measure. A code change is filed as an issue
(`Effect::File`) and a lesson sent to mike (`Effect::Lesson`). At start the harness part gives
the core each runtime's instruction rules and which runtimes report a cost
(`Part::instruction_rules`, `Part::cost_runtimes`); the core keeps them in memory and stores
neither. `offering::hidden_from` refuses an analyst's reads of the holdout, the hidden tests and
the scorers where a command is admitted, and `offering::narrowed` takes the hidden paths out of
its `search` and `change` (`docs/commands.md`, "The analyst and its offerings").

## Where a stage's instructions come from

The project supplies `.temet/flow.toml` and role files such as
`.claude/agents/NAME.md`. In `crates/world/src/selection.rs`, `World::issue_flow`
uses the saved, checked stages in dependency order when the issue has them.
It keeps the repository facts and defaults. Clearing the list restores the
project stages for work still to start. The scheduler, stage rows, role choices
and briefs use the same definitions.

Each session gets its stage instructions followed by
facts (the issue, the approved plan, the earlier points, the head, the checkout it works in)
and the commands that record a result and reach the issue's other sessions. What stays in
`brief.rs` is those facts and the commands' forms; `crates/core/tests/no_role_text.rs` lists
the judging and behaviour sentences taken out of the core's crates and fails when one comes
back, and temet-herdr runs the same check over its `src/`. The investigator, which runs no
stage, keeps its own text.

The instruction text both systems give a session is built the same way from the file
(`temet_work_core::flow`, and temet-herdr's `src/stagefile.rs`):

- A session of a stage with no reviewers gets the body of its `agent` file, if named, then the stage's `brief`.
- A reviewer of a stage with `reviewers` is told the body of its role file (the text after
  the `---` header), then a blank line, then the stage's `brief`.
- An arbiter of such a stage is told the body of the role file its `arbiter` names.

For a fresh Claude Code session the runner looks up the selected project's
`.claude/agents/NAME.md` on the launch machine after folder preparation. A reviewer
uses its seat, or the first reviewer when it has no seat. One command reads the
frontmatter name from the work folder or, if absent, the source checkout there.
The program takes `--agent` with that name and adds `--add-dir CHECKOUT` only for
the second location. A missing or invalid definition fails the start. Embedded
defaults, files in other layouts and runtimes without agent options use the
instructions in the brief. Claude Code's existing `--settings` object includes
`"promptCacheTtl": "5m"` on fresh starts and resumes.

Each part is trimmed, and a missing part is left out. A role the project's stage file gives
no text, such as the arbiter of a review stage that names none, is told the default set's text
for that role, after a sentence saying so (`temet_work_core::flow::unnamed_role`).

The first session stage with `checkout = "worktree"` gives the author stage its name.
The refiner takes the first session stage before it. Each review and its arbiter
use the stage that names the reviewers. The first stage with `merge` names the merge.
A stage with `run` is a command. If a position has no stage in the file, an issue
at that position takes its name from the default flow. This fallback affects the name
only. For example, with an author stage and no review after it, the loop skips review.

A project with no stage file runs on the default set in this repository, `stages/default/`
(`flow.toml` and `agents/*.md`), and each of its prompts says so. temet-workd builds the set
in; TemeT reads it from `$XDG_DATA_HOME/temet/stages/default`, where its install puts it, and
`temet flow . init` copies it into a project as `.temet/flow.toml` and `.claude/agents/`.

The file's `[project]` table gives a project's facts: `branch`, `worktrees` (the folder
under the repository that issue worktrees go in), `agents` (the folder the role files are
in), and the `build`, `test`, `check` and `setup` commands. A fact a project leaves out takes
its value from the `[project]` table of `stages/default/flow.toml`: branch `issue-{n}`,
worktrees `.claude/worktrees`, agents `.claude/agents`, and no commands. An issue N's
worktree in repository R is `R/WORKTREES/BRANCH`, by default `R/.claude/worktrees/issue-N`.
The folder name comes from the project even when an open pull request or a linked branch
supplies the branch to check out
(`temet_work_core::flow::Facts::worktree`). An author's prompt names its branch, and every
prompt names the facts that came from the defaults, and the build, test, check and setup
commands the file sets. temet-workd places an author in its own worktree of the checkout at
that path, on that branch, made when the issue's author is placed and removed once the
issue's folder is released and no agent runs in it. The machine file's `authors = N` only
caps how many authors run at once on a machine; a folder's own place
(`worktrees/<project>/<n>`) is where the old pool worktree was, which the first preparation
removes. The project's `setup` in
its stage file runs in that worktree; the machine's `setup` setting is used only where the
file sets none.

A file that does not read is listed under Problems, and the project runs on the default set
until it reads. The stage file is read with the project's own file, which is read again only
when the default branch has a new commit, so a daemon that starts on a build with this
reading runs a project on the default set until its next commit. With a stage file but no
session stage with `checkout = "worktree"`, temet-workd keeps its review step.

The code-host part reads the stage file and the role files it names with the project's own
file, at the same commit, and the core keeps their text as the project's settings `flow` and
`agent.NAME`. A running reviewer's next-round message does not repeat its stage's text,
which is in its brief. `.temet-work/config.toml`'s `[briefs]` files still parse; only the
investigator's, which has no stage, is added to a prompt.

## The event loop

`temet-workd` runs on tokio (`src/daemon.rs`). One task owns the world. Its only I/O is lines
to standard error; the store's writes run in the writer task (`src/writer.rs`) and the parts'
I/O elsewhere. Everything reaches it through one bounded inbox:

- a request from the socket, from a thread per connection;
- the work a part asked for, coming back;
- a wake from a part's service that has news, such as herdr-core reporting a terminal's new
  state (`Wake`). The Herdr runner wakes the loop for a terminal update, a replacement
  list (including an empty one) or a disconnect. Title changes leave the loop asleep.
  A label change updates the labels used by the next terminal update.
- the configuration file's text, read by the thread that watches the file once its watch
  is in place and again each time the file is saved (`Config`); the loop applies only what
  differs from the text it last applied (`config::prepare`).

The loop takes whatever is queued, applies it, and ends the batch with `Host::flush`: each
part is asked what is due, the agents issues are missing are started, and the host hands out
the batch, its events with their times and the objects they changed (`Batch`, found by
comparing the world with its copy from the last batch, `crates/world/src/objects.rs`), with the
work it decided on. The loop sends the batch, its replies and its view to the writer task and
goes on with the next batch without waiting. The writer commits batches in the order the loop
made them, every batch queued since its last commit in one, and only when the commit returns
does it publish each batch's view, send its replies and start its work. No reply leaves and no
work runs before the events behind it are kept.

A pass that took only requests that change nothing (`Command::changes`), or nothing, while the
host holds nothing for a batch (`Host::settled`) and no part is due, is not flushed: its replies
go to the writer behind the batches before them, and its view is built if one is owed. The
comparison with the copy reads only the count of events, the counters, the time of the last
event and the client leases while the events since the last whole comparison were only a
client's lease, record and text writes (`Snapshot::diff_client_writes`), and the whole world
after any other event and at least every 5 s (`WHOLE_DIFF_EVERY_MS`). Every ten minutes the
loop prints how many times it flushed and how long that took, how many comparisons were whole
and how many narrow, how many passes it did not flush, how many times it built the view and
the requests it answered by command, each with the time taken.

A commit that fails keeps none of its batches. The writer answers each of their requests with
the store's reason, settles their work as lost without starting it (a command waiting on that
work, such as a person's refine waiting on the tracker, is answered with the same reason), and
tells the loop
(`Input::CommitFailed`), which answers the replies it holds, loads the store again
(`Host::reload`), and takes no other input until the load returns. Each batch carries the
count of reloads before it, so the writer drops, with the same reason, a batch the loop made
before it heard. A load that fails stops the daemon, so a database that cannot be reached
stops it too.

Between commits the writer turns its claimer every 10 s, which renews the claims every 30 s, samples the database's statement
figures every five minutes, and once a day, first at its first tick, prunes with the windows
the global settings `keep_agent_changes` and `keep_writes` give (`docs/settings.md`).

### Record revisions and command progress

The core compares a guarded command's expected version after admission and before it
makes events. Applying an event advances the relevant record's revision. The issue
and milestone run objects keep their revisions, and facts keep the revisions of
settings and mirror reservations. The stream claim and commit checks still run when
the daemon writes those rows. Each mirror read attaches versions from the editable
fields it returns and the reservations visible when it started. The global holder
compares the latest observation and serializes accepted edits of the same object.

The daemon publishes pending progress when it takes an admitted changing request.
The writer publishes terminal progress after the commit, with the service result for
mirror writes. A failed commit publishes refused progress for the affected requests.
The two socket watch forms subscribe before their initial answer and consume progress
separately from view builds. Lagged followers reconnect from a new view.

Shared daemons send transient progress through a bounded queue to the store's existing
notification channel. The store listener distinguishes progress from event notices and
leaves the event cursor where it is. A daemon drops echoes of its own notices.
Progress has no idle timer and requires no extra view build.

### Several daemons on one database

Any number of daemons may share one database, each started from its own machine file. A
daemon on a database always works as one of several, even when it is alone; `--once` and a
daemon on the event log work alone and decide everything.

What a daemon holds comes from its claimer (`src/claimer.rs`), which the writer turns every
10 s and the start turns once before the configuration's events apply. A turn renews what the
daemon holds, for 60 s, when 25 s have passed since the last renewal that succeeded, so every
third turn (`RENEW_AFTER_MS`): a renewal rewrites the row of every claim the daemon holds, so
it is done once per half term and not every turn. A turn gives back each claim it holds on a project or issue its machine does not work (`Store::release`,
`sql/release.sql`, which ends the lease at the same epoch), in one statement and only when there is one. It also takes the daemon's own origin stream, and the global stream and each of its projects when no daemon holds them; takes
its share of the open issues no daemon holds that its machine can work, those that the same machines can work
divided among the live daemons of those machines; and takes over a claim of another daemon, except its origin and what its own machine does not work, that it has seen lapsed, at the same
epoch and lapse, for 30 s by its own clock (`take_over` in `sql/take_over.sql`, which moves the
epoch, so the old holder's later commits keep nothing). A lapsed claim is never taken as a free
one. What it holds goes to the loop (`Input::Claims`) and into the world (`World::claims`).

Each daemon's machine has a name, which is also the daemon's name in the store
(`database::keep_daemon_id`, kept in `machine` beside the log). The host puts it in the world as
`World::here`, which is not stored; without one, as in most tests, it is `local`. The world holds what each
machine's file lists (`World::listings`, `crates/world/src/listing.rs`), one object and one event
(`MachineListed`) per machine on that machine's own origin stream, so each daemon writes its own.
`World::listing_events` joins the lists and gives the events that bring the projects, folders,
groups, limits, accounts, variants, schedules and settings in line with all of them. Every daemon works them out, after
each list it logs or follows, at its start and when it gains the global or a project's stream,
and logs the ones on streams it writes, so the holders of those streams stay their only writers.
Nothing compares the lists on a timer.

Routes (`crates/model/src/route.rs`) and the runtimes a machine may start are never joined.
`World::route_for` (`crates/world/src/route.rs`) reads them from the list of the daemon that
looks after the machine a start runs on, so every daemon gives the same answer.
`World::selection_on` applies the route, names where each value is from and says when nothing
may start. It reads no clock and no usage. `World::start_wait` and `World::launch_wait` hold such
a start before a slot is taken and again before its program runs. A `[[route]]` names agents
only, and the core compares their runtimes as text.

`World::schedule_target` applies a route for schedules as a run is placed and keeps what it
gave in the run's target, which the runner builds the session from.
`World::schedule_rerouted` ends a run whose route changed before its session started.
`World::summary_model` applies a route for summaries as each call is made.

A folder belongs to the machine whose file listed it: its own, or `Folder::keeper`
(`FolderKept`) for a checkout over SSH. A daemon looks after its own machine and the machines
of the folders it keeps (`World::reaches`), and only those are in the machines whose disks are read, schedules may
run on and cleanups look at. The runner part asks `Reach::host` before it runs anything, and that refuses any other machine.
`World::workers` says which machines can work an issue. When more than one has its
repositories, the daemon that claims the issue logs `IssueHomed` once, and placement, which every
daemon replays, gives it folders and groups of that home only and waits until there is one. Placement reads stored facts alone: never `here` or the
claims. A daemon reports what only it sees of its folders and accounts (`WorktreeRemoved`, `WorktreeLeft`,
`SwitchBackFinished`, `UsageRead`) on its origin stream while another machine's file is in the world,
since the global stream may be another daemon's.

`LocalNamed` gives the `local` of a store written before machines had names the name of the first daemon to
start with the global stream (`crates/world/src/naming.rs`). A load gives rows that still say `local` the same name before
the host copies the world, so it writes none of them again. A stage file's `on` and a `machine` setting
keep the word, which each daemon reads as its own machine (`World::on`).

The core decides only under those claims and applies every event. An issue's agents, merges,
reviews, fixes and closes go out under the issue's own claim. Filing a piece with
`--part-of` uses the parent issue's claim. Other filings, investigations, trend reads,
analyses, replays and lessons use `global`. Worktree upkeep is done by the daemon that keeps
the folder, or under the folder's project claim while no other machine's file is in the world
(`World::acts_on`). An analyst's start, a replay, a
lesson and a filed issue are carried out only by the daemon that logged the event that asked
for them (`Effect::committer_only`); a daemon that follows that event applies it and carries
out none of them. The
runner reminds, stops and continues after a usage limit only the agents of issues its daemon
decides for (`World::looks_after`), though it sees every agent waiting. An event
whose stream another daemon holds is dropped where it is reported: that daemon reports it from
its own parts. Only a project's claimant asks its tracker, and only the global claimant an
area's, so daemons without the claim make no request to it; an issue's sync goes on its
project's stream (`IssueSynced`), so the claimant writes it for every issue of the project and
the issue's holder hears it from that daemon. A batch keeps only the rows of the streams the daemon writes (`World::writes`,
`World::owner`): those it holds, an issue no daemon holds of a project it holds, and a project
no daemon holds when it holds `global`, as a new one its configuration adds. The rows of each
stream it gains go whole in its next batch. A text kept by its content (a key that starts with `sha256:`: a brief, an issue's text, an instruction file of a manifest) is claim-free: it has one possible content, so every daemon that writes it writes the same row, and a batch keeps its put whether or not the daemon writes the project's stream, and names no owner for it. A store refuses a commit that writes a stream
another daemon holds, lapsed or not, and names that daemon.

The claim decides who writes; each stream's version guards a handover. A daemon that takes a
claim over may do so before its follower has brought the old holder's last events, and what it
decides then rests on a world behind the stream. So each batch carries, for every stream it
writes, the stream's last number the loop had applied, loaded or followed (`Batch::applied`,
filled by `Shared::mark`), and the store takes the higher of that and where the handle's last
load or commit left the stream (`contract::expected`). A load sets both to what it read, not
to the higher, so a database restored to an earlier copy is not expected at numbers it no
longer has. A summary describes an issue another daemon may hold, and is checked against the
global stream alone: its events and the rows they change are the global stream's, and a later
change to the issue gives its input a new fingerprint, which queues a new summary. In the
same statement as the claims, after them, `sql/commit.sql` locks the
`streams` row of each stream written, in key order, and a stream whose last number differs
keeps the whole commit out and is named `stale` (`contract::stale`). That is a commit that
fails like any other: the loop answers the replies it holds with the reason and loads the
store again, which leaves its claims as they were, and it decides anew on the world the load
gives. There is no condition per table: a row is written only by the stream's writer, and the
stream's number says whether that writer has seen everything before it. The check is the
build's, not the database's: an older `temet-workd` on the same database sends the
`commit.sql` it was built with, which has no expected numbers (`$24`), and its commits are
checked for claims only. Agent ids carry the daemon's name
(`author-ankh-3`) and decision numbers fall in a slot of 16 the name picks, so two daemons never
give out one id. A daemon refuses a command about an issue another daemon holds and names the holder.
Without `global` it also refuses commands that change settings, holds or outside
writes and filings without `--part-of`. A change to projects, groups, agents or a machine edits the
machine file of the daemon it is sent to.

A follower task reads what other daemons commit from where the load left off (`Loaded::after`:
each stream's last number and the oldest transaction then running) and the loop applies each
event once (`Host::follow`): it passes over its own events and every event whose number its
stream has reached. Of what a followed event leads to, the loop carries out what it acts on,
such as stopping its agents when another daemon's sync closed their issue; the daemon that
committed the event carried out the rest. A followed event that reopens a done issue loaded
without its rows waits, as the daemon's own would, until they are read from the store. An event whose kind this build cannot read stops the follower in front of
it (`Page::unread`) and pauses the work of its project, or of every project for one under
none, until the daemon is upgraded; it is listed under Problems.

Notices (`crates/world/src/notice.rs`) are the conditions that wait on a person, kept as records.
At the end of each batch the host compares them with the world and its Problems
(`crates/core/src/host/observe.rs`) and logs a `NoticeChanged` event for each that began,
changed or ended. It looks at holds, pull requests to merge and stage files only after an event
the view shows or a change of claims, and at the Problems every time, with no read, timer or
wake of its own. The outcome of a start comes from `AgentNotStarted` and from `LaunchSettled`
with `up`, for the latest attempt only. Each record belongs to a stream (`Source::owner`): the
issue's, the project's, the global one for a problem worked out from what the global claimant
writes, or the daemon's own origin stream for a problem only that daemon sees. Only a daemon
that decides for the stream compares it. A daemon claims `origin NAME` as it claims the rest,
and no other daemon takes that claim over. The stream's row holds its records and the count
their ids come from, so a commit keeps the event, the row and the count together or none. After
a start, a problem's record ends only once the part that listed it has had its first work back,
or, for a line no part lists, once no work is out.

The writer is the one place that publishes them (`src/notices.rs`). It applies a batch's kept
changes, and those the loop followed from other daemons, to one board, and sends each visible
change as one line to every `watch` and `watch_summary` connection. A connection takes the
board and its place in the changes in one step. After a failed commit the board is set to what
the store loaded, and followers hear the difference.

The loop pauses itself, starting and merging nothing, once 45 s have passed since the last
renewal that succeeded, on a clock that counts sleep (`CLOCK_BOOTTIME` on Linux, the monotonic
clock on macOS, which counts sleep there), so it has stopped before its claims lapse at 60 s;
it looks at least once a second while nothing comes in, and goes on after the next renewal.
A part may keep its services' answers for the next daemon (`Part::kept`): the tracker part
hands out the GitHub API's answers with their ETags as they are kept or dropped, the code
host's among them since the two share the API. A daemon on a database writes them to `facts`
with its batches and seeds its parts with them at start (`Host::seed`), so a daemon starting
again, or starting to find a project another daemon held, reads with those ETags and GitHub
answers 304 for what has not changed. A daemon that takes a project over while it runs is not
seeded again, and reads that project once without them.

The rows a sync changes are written by the issue's holder once it has followed the sync, so a
sync committed while that daemon is stopped is in none of the rows its next load gives it, and
its reader starts after it. Each daemon therefore keeps, with each commit, where its reader
stands (`Shared::stamp`, a fact `followed` under its name); at start it reads the syncs
committed since then of the issues it writes and applies them before anything else
(`Shared::missed`, `Shared::catch_up`).

Each daemon's own world counts the events in the order it applied them (`World::applied`, an
agent's `started`), so those counts differ between daemons; each such row is written by one
daemon only.

A load adds up the streams' last numbers. They have no gaps, and they still count the events
retention deleted. When the stored count is lower, the load takes that sum and the time of the
last event kept (`AfterLoad::last_ms`). So a daemon counts what others committed while it was
stopped. The holder of the global claim writes the corrected count and time in its first batch,
under its claim, even when that batch has no event (`World::recounted`). A daemon without the
claim corrects only its own world. The syncs a daemon then catches up on change neither the
count nor the time (`Host::catch_up`).

The rows with the count and the time belong to the holder of the global claim. They stay as it
last wrote them while other daemons commit on their own streams. `store::history::verify`
compares the rows as they are stored, before any correction. It accepts a count and time that
lag when all of these hold.

- The streams are numbered and no event is gone.
- The replay gave exactly that count and time at the end of one transaction.
- That transaction is the last one of the daemon that committed the last global event, or a
  later one.
- Every transaction after it is another named daemon's, and there is at least one.

It lists such a count and time under `Verified::behind`.

The check also compares each stream's events with the stream's last number. A stream that lacks
events is a failure (`Verified::missing`), except where retention explains it. Retention deletes
only the state changes of a done issue's agents. So the issue must be done, the rows of its
agents must show state changes that no kept event made, and the stream must lack at least one
event for each such agent. Which events are gone is not recorded, so the check lists those
streams (`Verified::pruned`). The stored count must then be the sum of the streams' numbers. The
stored time may be later than the last event kept only when it is the time of such an agent's
last state change and its stream lacks its last event. An agent, step or issue row may differ
only when the issue's stream lacks events. An event the build cannot read ends the check with an
error.

With nothing queued the loop sleeps until the earliest time a part
asked for (`Due::next_ms`) or the next investigation may start, and with nothing due until
something comes in. Nothing runs on a fixed clock.

A part decides on the loop, and `carry_out` returns its I/O as work
(`Outcome::Later { events, work }`, `crates/model/src/host.rs`). The events are applied at once,
so an agent being started is numbered before the next one; the work runs as a future
on the runtime, or, when it blocks, on the daemon's pool of blocking threads, at most 32 pieces
at once, which a read of code a socket request asks for (`change`, `show`, `search`, `screen`,
and `ci` on a code host whose calls block) shares; a `ci` on GitHub is a future. What it
brings back goes to the same part's `settled`, which says what it leads to against the world
as it is then. A part decides no command: it hands back the role files a workflow command
names, or what a reviewer opened before its verdict (`Outcome::Finish`), and the host finishes
that command at once against the same world (`host::finish`). A command that waits on a part, such as filing an issue or a person's refine,
gets a ticket that `Host::settle` answers when the work comes back; the loop answers other
requests meanwhile. Tests and `temet-workd --once` use a host made with `Host::new`, which runs
each piece of work in place, depth first, as it is decided; `--once` commits its one batch
before it prints.

A front end follows the view instead of asking for it (`watch`, `docs/commands.md`). After a
batch that changed what the view shows, the problems, the addresses or an agent's reading, the
loop builds the view once, while something follows it, and every follower is sent the same
line; a follower that reads slowly gets the latest. A client's lease, record or text write
changes nothing the view shows (`temet_work_core::view::shows`), so it builds no view; it
reaches a follower as news. The loop builds the view, and the status page's public view, at
most once a second (`VIEW_EVERY_MS`): a change within a second of the last build is built when
the second has passed, with whatever else changed meanwhile, and the loop wakes for it even
when nothing comes in. The loop compares what the last view was built from in place and
copies the problems, addresses and readings only when it builds. The desktop app follows it this way. The view carries the
time of the last event, and each agent's 30-minute series ends at that minute; between views the
app moves the series on with its own clock, since between two events nothing in the world
changes.

A fact is read once, in one place, each time it can have changed, and shared as an event:
other parts, front ends and agents' MCP tools read the world or follow the view, and do not
call the service. GitHub's two modules call its REST API from the daemon's process with
temet-work's own client, `github::rest` (`crates/services/github/src/rest.rs`), one for both
(`github::GitHub`): one pool of connections and one store of answers. Its calls are futures on
the daemon's runtime, and a code host's or tracker's calls take `&self`, so reads, merges and
`ci` asks on one service run side by side; a service whose calls block, as GitLab's and Jira's
do, is held behind one lock (`codehost::Blocked`, `tracker::Blocked`) and called on the pool.
The client is built as radar's GitHub client is: every read
goes with the ETag of the last whole answer to it, so an unchanged one comes back 304, costs no
rate limit and is answered from what the client kept; a write is sent once and never tried
again by the client; each request has a connect timeout and a timeout, and a body has a cap; a
list that changes while it is read page by page is read again, then refused; after GitHub refuses
a request for a rate limit, nothing more is sent on the token until the time that answer gives
(`Retry-After`, else `x-ratelimit-reset`, else a minute, at most an hour), and a call made
meanwhile fails at once with `Kind::RateLimit` and that time, so the parts' own timers cost no
request while the limit holds. The GitLab and Jira
services still start `glab` and `curl` for each call.

A pull request in review is read every `ci_every` with its CI only until CI has finished for the
round (`ChecksFinished`); after that only a conflict, a close, a new branch or a new head can
change what the loop does, so the pull request is read alone, as it is before a merge. A new head
pushed during the review clears the round's CI result, so the next read has CI again. A read with CI gives each
check of the head commit, which the part keeps, and an agent's `ci` is answered from them while
they hold: until a delivery names the pull request, a read finds another head, or the issue
leaves review while no channel says when the pull request changes. Otherwise `ci` asks the code
host with the same client, so checks the daemon has read come back 304 from what it kept; asks
for one pull request at the same moment share one call (`codehost::share`), and GitHub's module
reads a failed job's log once and keeps it, since a finished job never changes. With nothing
changing, an hour costs only conditional reads (`tests/quiet_hour.rs`).

A check that fails on a pull request is read again on the default branch's head
(`CodeHost::main_ci`, once for the repository whatever the number of pull requests that failed
in the same read). When the same check fails there too, `ChecksFinished` carries it in `on_main`,
not in `failing`: the issue waits as "main is red: CHECK" (`Issue::main_red`) with its round, its
send-back count and its author's step unchanged, and one issue titled "Main is red: CHECK", with a `fix: ` type where the project lists `issue_types`, is filed
in the repository's project, by the daemon, unless an open issue of that title or another held issue
already covers it (`World::main_red`; a second pull request names the one filed). A report that
also has checks failing only on the pull request goes back to the author with those. While issues
are held, the part reads the default branch's checks once for each repository every `ci_every`
(only on a delivery for CI or a push on the default branch while its channel is connected), and
when each check that holds an issue passes there it asks the code host to run the pull request's
failed checks again (`CodeHost::rerun`; GitHub re-runs the failed jobs of the head's failed
workflow runs) and reports `MainRecovered`, so the issue's checks are read again. A new head ends
the hold. A code host that offers neither read nor run answers `NOT_OFFERED`, and its failures go
back to the author as before. Nothing is read when no check fails and no issue is held.

A GitHub project can name a webhook channel (`webhook_channel`, `docs/configuration.md`): an
address that streams the repository's webhook deliveries as server-sent events, in smee's
protocol. `github::channel` holds one connection per channel, shared by the tracker and
code-host services, as a task on the daemon's runtime, through the daemon's own HTTP client, the
REST API's. The task waits on the stream, on a stop its last follower sends as it goes, and on
the idle deadline at once, so it does nothing until one of them comes. It connects again after
a drop, waiting from 1 s up to a minute, and starts again from 1 s only after a connection
carried more than its first event or lasted 30 s, so a channel that accepts and closes at once
is not asked every second. When the repository has a secret, the channel checks
`X-Hub-Signature-256` over the original body. Each service takes the accepted
deliveries for a repository once and wakes its part as shown below. The tracker
takes issue changes. The code host takes pushes, pull requests and check runs.
An accepted `pull_request` delivery with a same-repository source and branch
also updates the local Problems listing, even after review ends. This state
travels separately from the project feed. Successful review, merge and
`ci ISSUE --json` pull reads update it too, in request start order. A late
answer can supply evidence after tracker closure without advancing the issue.
A failure leaves the last known state in place.

The project claimant reconciles those deliveries with observations from the
existing tracker, review, default-branch check and Git reads. Each read carries
its source and the project's observation sequence at the start. A read cannot
replace a newer observation of the same subject. The claimant commits
`RepositoryChanged` with the baseline and delivery IDs needed to recognize a
repeat. A delivered branch push with two usable endpoints gets one comparison
through the shared client, limited to the first page of 100 commits.

An enabled event schedule keeps its installation time and position in the project
feed. The claimant matches each new local change in order, including changes in
the same millisecond as installation. It records matches in the same batch.
The schedule queue keeps the distinct causes, the last matching change and its
named captures through debounce and retry. The writer releases the work after
commit. Followers and replay apply the recorded queue decisions without matching
again. Event schedules use the existing feed and the schedule queue's next wake.

A person's `on`, `off` and run requests are events on the project's stream, so the
claimant orders them with its other queue decisions. The queue keeps each switch
with a revision beside the entry. An entry that is off takes no arrival and keeps
its active runs. A run request joins the one waiting run and is due at once. The
list, the view and followers share one summary per schedule, built from the plan,
the queue and the run records. `schedule test` uses the matcher, the prompt and the
placement rules of a real run and applies no event. The gallery is text
in the core that the flow file's own reader checks.

The project claimant places a ready run through the machine slot requests.
It commits the run and its history boundaries before starting preparation.
The runner uses the checkout lock and reads the committed changes through
the writer. The harness supplies a program builder for each session runtime.
A second commit records the launch attempt and any credential digest before
the terminal starts. A successor follows that attempt by its labels and
collects the saved output. The run keeps its place through terminal shutdown.
Completed runs and their text belong to the project stream.

A finished run's report goes to one comment for each schedule and issue or pull
request. The project keeps the comment's id, the newest run it should hold and
any write under way, apart from the runs, so pruning a run keeps the comment.
The claimant commits the intent to write before the tracker or code-host part
makes the call. After a lost answer, a restart or a change of claimant, the
holder waits for the write's deadline and reads the comment back by its marker
before it writes again. The parts also give the runner a bounded read of recent
issues and pull requests, which it compares with the runs' markers.

A schedule that opens an issue or moves milestones runs in the daemon, with no
machine, slot or checkout. The core decides each step of an issue run and the
tracker part makes the calls (`crates/world/src/schedule_issue.rs`,
`crates/parts/tracker/src/schedule.rs`). The run and its intent to create are
committed before the request goes out. The project's queue keeps the last
issue's key and that intent apart from the runs and the definition. After a lost
answer, a restart or a change of claimant, the claimant looks for the run's
marker before anything else is created. A milestone run validates every target
first and changes them all in one event. A run that waits for a milestone to
empty asks the tracker part for one whole read of the project. It is judged
again when a newer read of that project has ended, and no timer of its own runs
(`crates/core/src/schedule_milestone.rs`).

Project followers receive each committed change separately from the summary
snapshot. The store resolves a history cursor by project and change ID, then
filters by kind and reads in project stream order (`docs/commands.md`, “Repository
changes”).

| Delivery | Wakes |
|---|---|
| `issues`, `milestone`, `label` | the tracker part's sync of that project |
| `pull_request`, `pull_request_review`, `check_suite`, `check_run`, `workflow_run` | the code-host part's read of each pull request in review it names, with CI while the round's CI has not finished |
| `status`, CI that names no pull request | the code-host part's read of each of the repository's pull requests in review |
| a `push` to the default branch | the code-host part's read of each of the repository's pull requests in review, at once and again `ci_every` later: GitHub works out whether each one now conflicts after the push, and sends nothing once it has; the read of the main pipeline a merge waits on; and the read of the project's own file at the new head, at once |
| CI on the default branch | the code-host part's read of the main pipeline a merge waits on, at the next ask to merge, and its read of the default branch's checks for the issues that wait on a red default branch |

Neither part reads a project every `sync_every` or `ci_every` while its channel is connected;
a read that failed is tried again after that time, and so is a read of a pull request that found
no CI run, once: no delivery may come for it, since CI that skips the change, or a pull request
that conflicts, starts no run, and the second read lists the problem or reports the conflict.
Nor is the main pipeline a merge waits on read every `ci_every` while it runs; one with no run
yet, or whose read failed, is. Each connect gives one sync and one read of each pull request in
review, for what came while it was down, at most once each `sync_every` and `ci_every`, so a
channel that keeps dropping is not read again at each connect; and a pull request that
enters review or a new round while it is connected is read once, since its delivery may have
come before. When the channel drops, the timers run again. The part whose service says it reports
a channel's state (`Channel::reports`: of GitHub's two, the first to follow the repository)
reports it when its service's differs from the world's (`Event::ChannelChanged`: connected, lost
or off), so each change is logged once, and the view carries it. The work loop still acts on the results
of the reads each delivery wakes. With the channel connected and nothing changing, an
hour makes no request (`tests/quiet_hour.rs`).

## How parts meet

A part never names another part. They meet through the core's events and effects, and
the host in `temet-work-core` routes them: it logs each event before applying it, then
offers each effect the event led to to every part in order until one carries it out. What
an effect leads to is handled before the next effect.

Starting an agent shows the path. The loop decides to start a refiner on an issue. The
harness part asks the loop for the agent's id, folder and brief (`World::launch`),
makes the program with its harness, and asks for it to run (`Effect::Run`). It does no file
work itself: the harness also gives the program that trusts the agent's folder, on the
machine the folder is on, this one or another, which first makes the folder for an agent
that holds no work folder, such as this refiner. The runner part runs that program on the
machine first (`Runner::exec`), as work. The runner part starts the
agent's program in a terminal labelled with the agent, group, issue and role, and reports
`AgentStarted`. From then on the runner part turns the terminal's updates into the
agent's state. Neither part names the other.

For fresh built-in sessions the harness supplies an interactive program and a
screen check. A failed resume that can start fresh follows this path too.
The runner writes the task once to a private file on the daemon machine before
starting the terminal. The launch stays pending until a worker sees an empty
composer, unlinks and reads the file and submits the text through the runner.
A remote terminal receives the same text over its usual connection.
The launch identity on the terminal is the agent secret's digest.

An eligible terminal gets at most one startup screen probe per second for
60 seconds. Busy or blocked terminals wait for a feed update. Only one probe
can run per terminal. Confirmation may press Enter twice more while the
pasted text remains in the composer. A refusal, an unconfirmed send or a timeout
fails the start and stops the terminal. On restart the runner reclaims abandoned
files and stops terminals with unfinished first submissions. It never repeats
the paste into such a terminal. Direct replay and external runtime programs keep
their existing argument contract.

After every batch each part is also asked what is due (`Part::due`): it returns what its
services have brought in, as events, the I/O it wants done now, and when it next has
something to do on its own. It says what is wrong for it now, such as a tracker that cannot
be reached, through `Part::problem`; the line stays listed until that is `None`.

## Who sent a command

The daemon tells an agent's command from a person's by what the request carries, never by
reading the process that sent it, so the same rule holds on the local socket, through the
SSH relay and over TCP, on Linux and on macOS.

A local agent receives an empty `TEMET_WORK_DAEMON` and the daemon's socket path, so an
address inherited from the terminal service cannot send its commands to another daemon.
An agent on another machine receives the SSH address of the daemon that started it.

The runner part makes each agent a secret when it starts it, puts it in the
agent's environment, and records only its SHA-256 digest, in `AgentStarted`. The part
reads 256 random bits from the system once, when it is made, and each secret is the
SHA-256 of those bits and a count, so making one on the loop reads no file. A request
that names an agent must carry that agent's secret.

A request that names no agent and changes something is a person's only when it carries the
person token: 256 random bits in `$XDG_CONFIG_HOME/temet-work/person-token` (else
`~/.config/temet-work/person-token`), mode 0600. The daemon makes the file at start when it
is missing and never replaces one, and reads it again for each changing request that
carries a token, so `temet-work token --person --new` counts at once. The command line on
a person's terminal reads the file itself; the runner sets `TEMET_WORK_PERSON_TOKEN` to
empty in every agent's environment, which tells the command line that the shell is an
agent's and that it reads no file. `src/socket.rs` (`peer_of`) compares the token's SHA-256
digest with the file's and hands the core a `Peer`: `Person`, or `Unproven` with the reason.
The core's `sender::admit` (`crates/command/src/sender.rs`) compares those digests with the ones on record and refuses a
request it cannot take at its word, before the step checks run (`docs/commands.md`).
Reading the system's random source and reading a file are I/O, so the core does neither.

A request can say it is from a read-only run (`Request::read_only`), as each from
`temet-work mcp --allow read` does. The daemon then refuses a command that changes
something, whoever sent it. A read is answered inside `temet_work_core::reading`, a mark on
the loop's thread that ends when the answer is made or panics. While it is there the runner
part looks whether the call the read needs is one of its runner's `acts`
(`Runners::add_acting`) and refuses the read before it hands out any work, so the threads and
futures that finish an answer carry nothing. A request that is not from a read-only run takes no part of this.

This was issue 304's choice between two ways. The first gives one side a credential the
other does not hold; the second asks herdr-core, the terminal layer, which terminal a
connection came from. herdr-core cannot say: the terminal id a client gives it is the
client's own claim. And since agents run as the person's own user, an agent can reach any
socket or port the person can, so an endpoint kept for agents alone would stop nothing. A
credential the agent does not hold is the only boundary a channel can keep, so the person
holds it, and the daemon trusts it on every transport. herdr-core's terminal labels still
say which agent ran where, for a person reading them; they decide nothing.

The boundary has a limit. An agent on a machine that holds the person-token file runs as
the person's user, so it can read the file on purpose, or unset its variables and
`TEMET_WORK_PERSON_TOKEN` and run the command line under a terminal. Both are deliberate
acts, and only running agents as another user or in a sandbox would stop them. A secret
taken from another agent's environment also passes as that agent, since the daemon no
longer reads processes to catch it. The boundary holds fully for an agent on a machine
without the file: another machine where no person works, or AgentCore.

The analyst is kept from the holdout, the hidden tests and the scorers the same way, at the
command boundary: `offering::hidden_from` refuses its reads of them, and its `search`, `code`, `change`,
`scores`, notes search, project steps and case reads leave them out. It runs as the person's user like every agent,
so it could still read those files, a checkout or the database on purpose. The refusals keep
them out of what temet-work hands it, so reading them takes a deliberate act; only running the
analyst as another user or in a sandbox would stop that.

## Rules the tests enforce

| Rule | Test |
|---|---|
| A part depends on no other part, and a core crate only on the core crates `[workspace.metadata.core]` lets it. | `tests/parts.rs` `no_part_depends_on_another_and_core_depends_on_none`, and on made-up crates `the_rules_hold_for_every_crate_of_a_core_of_several` |
| A part builds with the host's crate in its tests only, but for the two in `HOST_USERS`. | `a_parts_shipped_code_builds_without_the_host` |
| Every core crate is listed there and is in `crates/<name>`. Every other crate is a part in `crates/parts/<name>`, a service in `crates/services/<name>`, or the conformance crate in `crates/conformance`. | `every_crate_is_the_core_a_part_or_a_service_in_its_folder` |
| The conformance crate depends on the core and the parts, dev-depends on the core, the parts and the services, and nothing but the root package, for `temet-work ext test`, depends on it; the root `Cargo.toml` turns on no service's `fixture` feature. | `the_conformance_crate_tests_the_parts_and_services_and_nothing_uses_it` |
| The desktop app, `app/`, is a workspace of its own and depends on the core's crates only. | `the_app_depends_on_the_core_only` |
| Each committed `schema/<family>/v<major>.json` is the one the family's wire types make. | `crates/conformance/tests/schema.rs` `the_committed_schemas_are_current` |
| Each method of a family's traits is a request in its schema or listed in `<family>::wire::IN_PROCESS`, and each request is a trait method. | `every_trait_method_is_on_the_wire_or_in_process` |
| Every service runs the contract of each family it serves in the conformance crate. | `crates/conformance/tests/every_adapter.rs` `every_service_runs_the_contract_of_each_family_it_serves` |
| A service depends on the parts it serves only. | `a_service_depends_on_the_parts_it_serves_only` |
| A service serves each part from a module of the part's name (`github::tracker`), behind a feature of that name, that names no other part. | `a_service_serves_each_part_from_a_module_of_its_name` |
| No part names another part's crate or id, or a service's crate, and no core crate names one. | `no_part_names_another_and_core_names_none` |
| No core crate names a tool or service (GitHub, GitLab, Jira, Linear, herdr, tmux, Claude, Codex, mike, Slack). | `core_names_no_tool_or_service` |
| Only a front end uses a UI library. | `no_ui_library_outside_a_front_end` |
| No core crate holds more than 60,000 lines of Rust, its tests included. | `no_core_crate_grows_past_what_compiles_beside_the_others` |
| An analyst may read no scorer file of any core crate (`offering::SCORER_PATHS`). | `the_scorers_of_every_core_crate_are_kept_from_an_analyst` |
| Only the postgres service depends on a database driver (sqlx, tokio-postgres, diesel, rusqlite and the rest in `DB_DRIVERS`). | `only_the_postgres_service_uses_a_database_driver` |
| Each part, and each service in each part it serves, has one feature line in `Cargo.toml` and one `#[cfg]` block in `src/lib.rs`, and the root takes a service with none of its parts on. | `the_root_registers_each_part_and_service_behind_its_feature` |
| `parts()` returns exactly the parts compiled in. | `tests/configuration/mix.rs` |

temet-work ships as one build with every part and service in it, and that is the only build
the checks make.

## Adding a service in this repository

1. Make `crates/services/<tool>/` with a crate `<tool>` that depends on the parts it
   serves only, each optional. For each part it serves, add the feature `<part> =
   ["dep:<part>"]` to its `default`, and the module `src/<part>.rs`, declared in its
   `src/lib.rs` as `#[cfg(feature = "<part>")] pub mod <part>;`. A tool that serves
   another part later, as GitLab came to serve the tracker, gets one more module.
2. In the root `Cargo.toml`, add it to `[workspace.dependencies]` with
   `default-features = false`, add the optional dependency, and for each part it serves
   the feature `<part>-<tool> = ["<part>", "<tool>/<part>"]`.
3. Add it to each part it serves inside that part's block in `src/lib.rs`, behind
   `#[cfg(feature = "<part>-<tool>")]`.
4. Put the stand-in its tests run on (a recorded transport, a fake of the API) in
   `src/fixture.rs`, behind a feature `fixture` that turns on the part it serves, add its
   run to the conformance crate's `tests/<part>.rs` (and a live run to `tests/live.rs`),
   then run `cargo nextest run -p temet-work-conformance`.

## Extending from outside the repository

Decided on 26 November 2026; the research and the reasons are in `docs/extensions.md`.
Trackers and the parsing half of checks are WebAssembly components with enforced limits;
runners and harnesses are subprocesses speaking JSON-RPC lines over stdio. Each
family has one contract, generated from its Rust types: its wire types
(`<family>::wire`) and the JSON Schema made from them, committed at
`schema/<family>/v<major>.json` with a major version of its own. An outside extension
runs the same checks as a service in this repository, from `temet-work-conformance`
(`docs/extensions.md`, "The contracts").

In the crate layout each transport is a service of the parts it serves: a Wasm loader
serving the tracker (and checks, once they exist), and a subprocess bridge serving the
runner and the harness, and the tracker until a Wasm loader is built. Wasmtime is compiled only into the Wasm loaders, behind their
features.

The subprocess bridge is built (`crates/services/bridge`, issue #81). Each `[[extension]]`
of the machine file is one long-lived child the daemon starts at its start; the root
package adds it to the harness part (`Harnesses::add_blocking`), the runner part or the
tracker part (`add_tracker_extensions`, issue #82) beside the compiled-in adapters, behind
the features `harness-bridge`, `runner-bridge` and `tracker-bridge`. A bridged tracker says
its calls block, so the tracker part runs them on the daemon's pool, and it keeps each
project's addresses from its first read so the loop never calls the program. The
loop does no I/O, so a runtime whose program takes a call to make (`harness::Blocking`)
has it made as work: `Harnesses::carry_out` answers a start with `Outcome::Later`, keeps
the start in flight by issue, role, execution and seat, and `Harnesses::settled` turns the answer into the
same `Effect::Run`, or a problem, and frees the start either way. A bridged runner's feed
is polled by a thread of the bridge's own every 250 ms, which wakes the runner part when
there is news. `temet-work ext test` runs the conformance checks through the same bridge;
it is the one reason the root package depends on `temet-work-conformance`.

## Tests

| Rule | Where it is set |
|---|---|
| A test over 2 s is flagged slow and one over 20 s is killed. | `.config/nextest.toml` |
| A crate's whole suite stays under 15 s; CI fails when one goes over. | `scripts/test-budget`, run in CI |
| Most tests are pure core tests: an event goes in, state and effects are checked. They run in milliseconds. | |
| Services are tested through their family's contract, run by `temet-work-conformance`, with fakes and recorded streams, never live services. | `cargo nextest run -p temet-work-conformance` |
| Tests against live services run behind the conformance crate's `live` feature. | `crates/conformance/tests/live.rs` |
| Every store service runs the store part's contract (`store::tests::check`); the daemon's writer is tested over the store's fake (`tests/daemon_loop/writer.rs`). The event log's tests write a fresh file per test under `CARGO_TARGET_TMPDIR`. | `crates/parts/store/src/tests.rs` |
| The postgres service's tests run against the PostgreSQL test server, `temet-work-test-pg` on 127.0.0.1:5433, which `scripts/test-postgres up` starts in Docker without flushing to disk, and which `scripts/check-changed` and CI start whenever they test the crate or the root package. The root package's tests that start a `temet-workd` give each daemon a database of its own the same way (`tests/with_database`), name it in the machine file as `[store] database = "env:TEMET_WORK_TEST_STORE"`, and move an older log in with `temet-workd import` first. Each test copies a database of its own from a template made once from the migrations, in milliseconds, and drops it after. A test of several named cases (`tests/common`) runs them on its one database, emptying every table between cases, and names each case that fails. A reader there waits for every older transaction on the server, in any database, so the crate's tests run one at a time (`.config/nextest.toml`) and a test reads with a short deadline instead of once. They count each method's statements in `pg_stat_statements`, check that the frequent reads can use their indexes, compare every migration with `migrations/CHECKSUMS`, and CI runs squawk on each migration a change adds (`crates/services/postgres/.squawk.toml`). | `.cargo/config.toml` (`TEMET_WORK_TEST_DATABASE`), `crates/services/postgres/tests/` |
| A crate's tests test that crate with its own fixtures. A change that fails another crate's tests is a coupling fault to fix, not a snapshot to record again. | |
| While working, run only the changed crate: `cargo nextest run -p <crate>`. CI runs the crates a change touches, the crates that build with them and the crates whose tests use one of those, with the budget; the root package, the integration layer, when it or a core crate changed, and on main for every change; the workspace and `cargo deny` when a shared file changed; nothing for `.md` files and `docs/`. A dev-dependency is not followed on to the crates that depend on the one that has it. | `scripts/check-changed`, `scripts/test-check-changed`, `.github/workflows/ci.yml` |
| Every test runs sandboxed (`TEMET_WORK_SANDBOX=1`) and in UTC. | `.cargo/config.toml` |

## What comes next

In this order:

1. The settings chain (`docs/settings.md`): global, area, project, milestone and task
   levels, with roles inside each; harnesses and runners chosen by it; every part tested
   with two services at once. Done: the levels and the roles inside them are built, the
   `runtime` setting chooses between Claude Code and Codex and the `runner` setting chooses
   the runner, and the tracker, code-host, harness and runner parts are each tested with
   two services. The runner part's two are herdr and tmux: `runner = "tmux"` starts agents
   in tmux, and two issues, one on each runner, run at once (`tests/daemon/runners.rs`).
2. The app's theme and parts, then the navbar with areas through review (`docs/ui.md`).
3. The desktop window on GPUI, drawing the daemon's view data.
4. Areas, stage 2: one issue across several repositories, merged in order
   (`docs/areas.md`).
5. GitLab as a code host and as a tracker. Done: `gitlab::codehost` and `gitlab::tracker`.
6. Overturning a decision by command, and rules proposed from overturns. Done: the loop applies an
   overturn itself, and a kept rule ends every brief written afterwards (`docs/commands.md`).

Store follower failures reconnect from the last successfully delivered page, with waits doubling from one second to one minute. Failed follower objects are replaced, including after a task panic. Claim renewals double their retry wait from ten seconds to five minutes; the shared daemon still pauses after 45 s without a successful renewal, before its claims lapse at 60 s. A daemon with no claimer renews 25 s after its last renewal that succeeded, and after a failure on the same backoff. Failed statement samples wait from five to thirty minutes; failed retention prunes from one to seven days. Each operation has an independent count and appears under Problems until it recovers. Successful operations restore their ordinary cadence, and retry counters reset on daemon restart.

External runner feed errors back off: extension polls start at 250 ms and tmux polls at one second, doubling to one minute. Healthy polling retains its normal cadence. Bridge process-exit notifications are handled during a retry delay, and a successful start or reconnect clears the delay. Merge transport errors double their wait from one to thirty minutes per issue; a successful merge clears the count. Problems shows each failed operation and its retry state.

Failed tracker syncs and codehost pull-request, project-file and main-pipeline reads double the configured polling wait up to thirty minutes; a configured interval longer than that is preserved. Successful reads reset the failure count. Genuine pending or absent CI keeps its normal cadence. New channel deliveries, pushes and changed pull requests can trigger an earlier read, so a failure does not hide new work for the length of its backoff. Repeated errors remain visible under Problems.
