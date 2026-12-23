# Settings: defaults at every level

This is how temet-work decides how a piece of work is done: how many review rounds there
are, where an agent runs, what it may do without asking, and the rest. Each setting is
written in one of the two files (`docs/configuration.md`), and can be set for one project,
milestone, issue or role by command. The runtime, model and effort an agent runs come from
the agent its group names, and only one issue, or an experiment over its project's new
issues, can set them otherwise.

## Machine limits and project worktrees

A person's `temet-work machine set pseudopolis sessions 4` changes `sessions` in
`[[machine]]` and takes effect on save. The same table holds `commands`, `accept`,
`disk_free_min`, `runtimes` and the machine's checkouts. The old `slots` key means `sessions`.
See the [two checkout forms and live commands](configuration.md#session-and-command-slots).

To limit a project across machines set `worktree_cap = 1` in its `[project.settings]`.
Remove the line to lift the cap. It has no role or task override.

The daemon reports these top-level entries in `.temet/flow.toml` under Problems
and keeps reading valid stages.

| Ignored entry | Where to put the rule |
| --- | --- |
| `worktrees` | Set `worktree_cap` at project level. The path `[project].worktrees` still sets the worktree directory. |
| `free_min_gb` | Set `disk_free_min` on the machine. |
| `sync_s` | Set `sync_every` on the project. |
| `[workflow]` | Define `[[stage]]` entries and select roles in `[[group]]`. |
| `[warm]` | Set `warm` and `warm_life` on the project ("Warm sessions", below). |
| `[shepherd]` | This job was dropped. |

## The chain

Every setting is looked up in one chain, most specific first:

| Level | Covers | Named as | Written in |
|---|---|---|---|
| Task | one issue | `radar#44` | no file: `temet-work set`, or a refiner's plan |
| Experiment | the issues of one project that an experiment's variant reaches | none; listings show it as `experiment 3` | no file: `temet-work experiment start` |
| Milestone | the issues in one milestone of a project or area | `radar:Clacks rework` | a `[[milestone]]` of the project file, or a `[[milestone]]`'s `[milestone.settings]` in the machine file |
| Project | one repository | `radar` | the project file's tables, or `[project.settings]` in the machine file |
| Area | the projects in an area, and the area's own issues | `guild` | `[area.settings]` in the machine file |
| Global | everything | `global` | `[settings]` in the machine file |
| Built in | the value in the code, when no level sets one | | |

The first level that sets a value wins; a level that does not set it passes the question
on. For an issue of an area, the project level is the repository the issue is worked in.
Which file a setting may be written in is in the table under "The settings", below.

The experiment level holds the variant of the experiment that reaches the issue
(`docs/commands.md`, "Experiments"): a role's `brief` text, which replaces what the
project file's `[briefs]` gives that role; a role's `variant`; or a role's `runtime`,
`model` and `effort` ("Runtime, model and effort", below). No `set` or `unset` reaches it,
and a value a person or a plan sets for the issue still wins over it. A stages variant is
not a setting: it is given to clients that read the issue's `workflow`.

## Roles

A setting can also be given for one role, such as reviewers. The lookup goes level by
level, and at each level it reads the role's own value first, then the value for every
role. So when the area gives reviewers `remind_after = 30` and the project gives everyone
`remind_after = 10`, reviewers on that project are reminded after 10 minutes, because the
project is asked before the area. For them to wait 30 there, the project names its
reviewers too. A setting that is not read at every level is looked up at its own levels
only (The settings, below).

Only a setting that is read for the role of an agent takes a role: those marked yes under
Per role in the table below. Every other is the same for every role. A role on one of
those is refused, naming the key: by `set` and `unset` with `--role`, and by the daemon
when it reads a role table in the machine file, such as `[settings.reviewer]`, and then
it does not start. A listing for a role shows such a setting at the value for every role,
which is the one in effect.

## The settings

| Setting | Written in | Per role | Read at | Built in | Read by |
|---|---|---|---|---|---|
| `runtime` | no file: the `[[agent]]` the group names for the role | yes | task | the build's default (`claude`) for an agent no group names | the harness part, which runs the runtime the agent's brief names (`claude`, `codex`, `gemini`, `opencode`, `agy`, or the id of an `[[extension]]` of the family `runtime`: `docs/configuration.md`, "Runtimes, runners and trackers from outside the repository") |
| `model` | no file: the `[[agent]]` the group names for the role | yes | task | the agent's model | the agent's brief, so the harness. A model belongs to one runtime: `model.<runtime>` names it, and a plain `model` is recorded for the runtime of the issue's agent ("Runtime, model and effort", below) |
| `effort` | no file: the `[[agent]]` the group names for the role | yes | task | the agent's effort | the harness part, for a runtime that takes one ("What each runtime takes", below) |
| `runner` | the machine file, `[settings] runner` | yes | every level | `herdr` when the build has it | the runner part, which picks its service by it: `herdr`, or `tmux` for agents in tmux on this machine (`docs/configuration.md`, "Agents in tmux") |
| `account` | the machine file, `[settings] account`, a list of `[[account]]` ids | yes | every level | none: every agent starts on the daemon's own sign-in | the loop, when an agent starts: the first listed account of the agent's runtime and machine ("Accounts", below) |
| `variant` | the machine file, `[settings] variant`, the id of a `[[variant]]` | yes | every level | none: the corpus is as it is | the loop, when an agent starts: the brief's passages the variant changes, and the config folder the harness part builds for its session ("Variants", below) |
| `worktree_cap` | `[project.settings]` in the machine file | no | project | unlimited | the daemon counts issues with worktrees across all machines through review. Give a positive integer |
| `warm` | `[project.settings]` in the machine file | no | project | `false` | the loop, which keeps a warm session for each session stage of the project ("Warm sessions", below) |
| `warm_life` | `[project.settings]` in the machine file | no | project | 60 minutes | the loop: how long a warm session is used after it started |
| `machine` | the machine file, `[settings] machine` | yes | every level | none: an author takes a folder on any machine, any other agent runs on the daemon's | the loop, per issue and role, when it picks an author's folder or where another agent runs (below) |
| `permission` | the machine file, `[settings] permission` | yes | every level | `auto` (or `default`, `acceptEdits`, `plan`, `dontAsk`, `bypassPermissions`) | the agent's brief; each runtime maps it to its own flags ("What each runtime takes", below) |
| `sandbox` | the machine file, `[settings] sandbox` | yes | every level | `false` | the `claude` runtime enables its shell sandbox on start and resume when set to `true` |
| `sandbox_hosts` | the machine file, `[settings] sandbox_hosts` | yes | every level | no extra hosts | the `claude` runtime adds these hosts to the sandbox's defaults |
| `ci` | the project file, `[checks] ci` | no | every level | true | the code-host part, per issue |
| `merge` | the project file, `[merge] how` | no | every level | `squash` (or `merge`, `rebase`) | the code host's merge |
| `merged_by` | the project file, `[merge] by` | no | every level | `daemon` (or `person`) | the loop, which merges the pull request itself under `daemon` and, under `person`, waits in merging for a person to merge it on the code host |
| `remind_after`, `reminders` | the machine file, `[settings]` | yes | every level | 10 minutes, 2. An idle agent that has never reported working or a finished turn is held as starting for three times `remind_after` (30 minutes), then listed under Problems, and is not reminded or stopped | the runner part, per agent's issue and role |
| `unpushed_wait` | the machine file, `[settings]` | no | every level | 30 minutes, 0 stops immediately | the runner part, before an automatic stop of an author |
| `starts` | the machine file, `[settings] starts` | yes | every level | 3 agents of one role that ended while one issue waited on them. Ends whose program was lost, as on a reboot, count separately, up to three times `starts`, and give up with a problem line of their own | the loop, per issue and role |
| `sync_every` | the machine file, `[settings] sync_every` | no | project, area, global | 60 s | the tracker part for each project or area |
| `ci_every` | the machine file, `[settings] ci_every` | no | every level | 30 s | the code-host part for each issue |
| `effort_cap` | the machine file, `[settings] effort_cap` | no | every level | `high`; a runtime that takes no `high` stops at its highest effort below `max` | the loop, when an issue goes back to be fixed again and its author steps up its effort ("Escalation", below) |
| `compact_at` | the machine file, `[settings] compact_at`, usually under `[settings.author]` | yes | every level | none: the runtime compacts as its own settings say. It takes 100,000 to 1,000,000 tokens | the `claude` runtime, which starts the agent with `CLAUDE_CODE_AUTO_COMPACT_WINDOW` set to it, so Claude Code compacts the agent's context at that size whatever the person's own `autoCompactWindow` says ("Keeping an author's context small", below); the other runtimes leave it out |
| `subagent_model` | the machine file, `[settings] subagent_model`, usually under `[settings.author]` | yes | every level | none: the agent's subagents run its own model, or the one their definition names | the `claude` runtime, which starts the agent with `CLAUDE_CODE_SUBAGENT_MODEL` set to it and `CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1`, so every subagent runs that model, including those whose definition names another; the other runtimes leave it out |
| `context_budget` | the machine file, `[settings] context_budget` | no | every level | 28,000 tokens | how much of the instructions, earlier steps and change each stage receives |
| `fresh_at` | the machine file, `[settings] fresh_at` | no | every level | 200,000 tokens | the loop, when a review round blocks: an author whose latest reading holds at least that much context is stopped, and a fresh author takes the round ("Keeping an author's context small", below) |
| `review_requests` | the machine file, `[settings]` | yes | every level | unset | the runner, once per seat and review round in a stage |
| `trial_issues` | the machine file, `[settings] trial_issues` | no | every level | 5 | the loop, read for a rule's issue when a person puts the rule on trial: how many issues the trial takes, and how many merged issues before it they are measured against (`docs/commands.md`, "Rules on trial") |
| `replay_budget` | the machine file, `[settings] replay_budget` | no | every level | 0: a replay starts no agent | `temet-work replay`, which reads it for the project from the machine file and the project's own file in its checkout: the most a replay's agents may spend, in cents. A replay's limit is the smaller of it and `--budget` (`docs/commands.md`, "Replaying a stage") |
| `analyse_every` | the machine file, `[settings] analyse_every` | no | every level | 7 days | the loop, read for a group that does `analyse`: how many days after its last analysis started the next one starts on the score group with the worst main score. A score group that falls below its interval starts one sooner (`docs/commands.md`, "The analyst and its offerings") |
| `analyst_budget` | the machine file, `[settings] analyst_budget` | no | every level | 0: no analyst starts | the loop, read for a group that does `analyse`: the most one analysis may cost, in cents, summed over its analyst agents. An analysis starts only while it is above 0 and only on a runtime that reports a running cost, and is stopped when it reaches it |
| `eval_main_score` | the machine file, `[settings] eval_main_score` | no | every level | `rounds_after` (or `accepted_first`, `ci_failures`, `corrections`, `corpus_tokens`) | the daily trend read, which finds the score groups that fell by it, and an offering's live experiment, which is judged by its issue score |
| `eval_cost_ratio` | the machine file, `[settings] eval_cost_ratio` | no | every level | `1.0`: a decimal of at least 0 with at most three places | the gates: an offering wins a replay only when it cost at most this times the control's cost |
| `investigate` | the project file, `[investigate] focus` | no | project, area, global | none | the investigator's brief, under each project's name: lines a person adds, such as the parts of the code another team owns |
| `case_test` | the machine file, `[[project]] case_test` | no | project | none: every eval case is refused for implement with "no case_test setting names the test command" | the runner part, which runs it in the project's case worktree at each case's base and head with `TEMET_WORK_CASE_TESTS` set to the case's test paths, one per line (`docs/commands.md`, "Eval cases"). It runs at old commits, so it names a program that is there at every one, such as an absolute path outside the repository: temet-work's own is `scripts/case-test`, given as the path of a copy, as `case_test = "/home/vimes/bin/case-test"`. A command the shell cannot find or run (exit 127 or 126) counts as not run, and the case is tried again |
| `setup` | the project file, `[checkout] setup` | no | project | none | the part that readies a folder, which runs it in each worktree, or the main folder, before an author starts there (`docs/configuration.md`, "Where authors work") |
| `brief` | a person's issue-role setting, or the project file, `[briefs] ROLE`: the text of the file it names | yes | task, project | none | the issue-role text is added to its next launch brief, independently of the project instructions; up to 4,096 UTF-8 bytes |
| `webhook_channel` | the machine file, `[[project]] webhook_channel` | no | project | none: the project is read every `sync_every` and `ci_every` | the tracker and code-host parts, which read the project when a delivery on the channel says something changed, and not on `sync_every` or `ci_every` while it is connected (`docs/configuration.md`, "A webhook channel") |
| `notify` | the machine file, `[[project]] notify` | no | project | none: the project sends no notices | the notify part, which posts one text for each of the project's stage changes and decisions, and for each problem line, to the address the variable (`env:NAME`) or file (`file:PATH`) holds, read at each post (`docs/configuration.md`, "Notices to a webhook") |
| `summary_model` | the machine file, `[settings]` | no | global | the selected runtime's small model | the global claim holder for all projects |
| `summaries_per_hour` | the machine file, `[settings]` | no | global | 20, or 0 to stop new calls | the shared rolling limit on summary attempts |
| `keep_agent_changes` | the machine file, `[settings] keep_agent_changes` | no | global | 30 days | the daemon, which once a day deletes the state changes of agents whose issue was done and last changed longer ago than this; the agents themselves stay (`docs/privacy.md`) |
| `keep_writes` | the machine file, `[settings] keep_writes` | no | global | 30 days | the daemon, which once a day deletes the writes an outside client asked for that finished longer ago than this; the events that asked for and finished them stay (`docs/privacy.md`) |
| `image_branch` | the project file, `[mirror] image_branch` | no | project | `temet-images` | the daemon, when an outside client submits an `image` `write`: resolves the project's configured branch (refusing conflicting overrides across active projects for the same repository) and snapshots it on the accepted write record so later setting changes or claim takeovers keep the original destination |

`temet-work settings` lists the same keys. A setting with no value and no built-in value,
such as `setup`, is left out of the listing.

Written in names the one file a setting may be written in. A key in the other file is
refused when that file is read, naming the file and the key where it belongs: `ci` in the
machine file's `[settings]` names `[checks] ci` in the project file, and `remind_after` in
the project file names the machine file. `runtime`, `model` and `effort` are refused in
either file, naming the agents. `temet-work set` reaches every level a setting is read at,
whichever file it is written in.

Read at names the levels a value is looked up at. `sync_every` and `investigate` are read
for a project or an area as a whole, so no task or milestone value of either would have an
effect. Such a value is refused, naming the key and the levels that read it: by `set`, in a
refiner's plan, and in a `[[milestone]]`'s settings in the machine file, where it stops
the daemon at start. A log written before this may hold one. It still replays, and
`temet-work status` still lists it with who set it. It is not listed as in effect:
`temet-work settings` shows the value from a level that reads the setting, and leaves the
setting out when there is none. `temet-work unset` removes it, such as
`temet-work unset radar#44 sync_every`. A refiner's `set` or plan that names
`investigate` is refused because only a person sets it. `webhook_channel` and `setup`
are read for a project alone, since each belongs to one repository, and only a person
sets them. Only a person sets `brief` too, at a task or project. `notify` is project-only
and person-only, and takes `env:NAME` or `file:PATH` and refuses a literal
address without repeating it: `temet-work set watch notify env:WATCH_HOOK`, or
`temet-work set watch notify file:/home/vimes/.config/temet-work/watch-hook`.
`analyse_every`, `analyst_budget`, `eval_main_score` and `eval_cost_ratio` decide what
the analyst may spend and what an offered change must
improve, so only a person sets them; a refiner's `set` of one is refused. Each is read for a
group at the level of its first project, else its first area, else the global level.
`keep_agent_changes` and `keep_writes` say how long the database keeps what it may let go,
for every project at once, so they are read at the global level alone, and only a person
sets them: `temet-work set global keep_writes 90`. `image_branch` belongs to one repository,
takes valid git branch syntax (including slash-separated names such as `assets/images`), is
read at the project level alone, and only a person sets it. `warm` and `warm_life` belong to
one project, and only a person sets them.

## Issue summaries

Set `summary_model = "codex:gpt-5.4-mini"` under the global `[settings]` to send
summaries to Codex regardless of which runtime starts agents. A plain model name
uses the global runtime. With no model set, a `[[route]]` whose `roles` name `summary` gives
the runtime and model (`docs/configuration.md`, "Routes"). Without one, the defaults are `haiku` for Claude Code,
`gpt-5.4-mini` for Codex, `flash-lite` for Gemini CLI and `opencode/gpt-5.4-nano`
for opencode. Antigravity CLI writes no summaries, so with `agy` as the global runtime
`summary_model` must name another runtime. A bridge advertises its own default. An unavailable runtime or an
invalid model appears in Problems and leaves the issue queued.

A sync that first supplies the issue body makes it eligible, even if the body is
empty. A change to the title, full body hash, stage or most recently ended step's
result replaces a queued request. Closing an issue counts as a stage change.
The daemon asks about the oldest change first, breaking ties by issue id.
It runs one call at a time across all projects.

An in-place `--once` pass saves the input for the running daemon to process.
The reservation commits before the call starts. A fingerprint is called once, with one
exception. When its call is known not to have reached the model, it is called once more
after the daemon next starts, and never again after that. A call is known not to have
reached the model when its program could not be started, when its 30 seconds to start had
passed, or when its program exited with a failure, the daemon had given it no API key or
sign-in file, and the runtime's sign-in check then says nobody is signed in. Claude Code
and Codex have such a check. Gemini CLI and opencode always count as signed in. A call for
a later input of the same issue ends the earlier input's second try. While
`summaries_per_hour` is 0 the second call waits.

The sign-in check runs after the program has exited. When a login ends between the two, a
call that did reach the model can count as one that did not, and its input is called a
second time.

A failure recorded before the daemon kept this is not called again. Its history says that
the program failed, and leaves out whether the call had reached the model. The issue gets
a new call when its title, body, stage or latest step result changes.

Each call counts against the limit until an hour after it finishes. Work has 30 seconds
to start and 30 seconds to run. A lost reservation counts until an hour after the daemon
records the loss.
Problems lists each failure with the first line the program wrote, as in
`ankh#1 model process failed: Not logged in · Please run /login`. The notice of it, and
the message to each `notify` address, hold only `ankh#1 model process failed`. A late
reply for an earlier fingerprint is discarded. While waiting or after a failure the issue
keeps its last successful summary.

## What each runtime takes

Each runtime says which models, efforts and `permission` values an agent of it may name;
the harness part reports them with the `runtime` choice, and the core refuses a model or
an effort the agent's runtime does not take, naming the ones it does. A model is a
pattern in which `*` stands for any run of characters.

| Runtime | Models | Efforts | Effort reaches it as |
|---|---|---|---|
| `claude` | `opus`, `sonnet`, `haiku`, `fable`, `opusplan`, `default`, `claude-*` | `low`, `medium`, `high`, `xhigh`, `max` | `--effort E` |
| `codex` | `gpt-*`, `o1*`, `o3*`, `o4*`, `codex-*` | `minimal`, `low`, `medium`, `high`, `xhigh` | `-c model_reasoning_effort=E` |
| `gemini` | `gemini-*`, `auto`, `pro`, `flash`, `flash-lite` | none: Gemini CLI 0.67 has no effort option | not passed on |
| `opencode` | `*/*`, a provider and its model, such as `openrouter/google/gemini-2.5-pro` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`; which of them a model has depends on its provider | the model's variant, `provider/model#E`, so only with a model |
| `agy` | `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-carbon`, `claude-opus-5-5`, `claude-sonnet-5-5` | `low`, `medium`, `high`, `xhigh`; which of them a model has is below | `--effort E` |

Antigravity CLI runs another model without saying so when it does not know a model's name,
or does not have the model at the effort asked for. temet-work therefore takes the exact
names only, and passes an effort a model lacks as that model's highest. With no model named,
`xhigh` is passed as `high`, which every model has.

| Model of `agy` | Efforts |
|---|---|
| `gemini-4-neon` | `low`, `medium`, `high`, `xhigh` |
| `gemini-4-hydrogen` | `low`, `medium`, `high`, `xhigh` |
| `gemini-4-carbon` | `low`, `medium`, `high` |
| `claude-opus-5-5` | `low`, `medium`, `high` |
| `claude-sonnet-5-5` | `low`, `medium`, `high` |

The program each runtime starts, with the task as the first prompt:

| Runtime | Program |
|---|---|
| `claude` | `claude --permission-mode P [--model M] [--effort E] [--session-id ID] --settings JSON TASK` |
| `codex` | `codex FLAGS [--model M] [-c model_reasoning_effort=E] TASK` |
| `gemini` | `gemini --approval-mode MODE --skip-trust [--model M] [--session-id ID] --prompt-interactive TASK` |
| `opencode` | `opencode mini --standalone [--agent plan] [--model M[#E]] --prompt TASK` |
| `agy` | `agy [PERMISSION FLAGS] [--model M] [--effort E] --settings JSON --prompt-interactive TASK` |

The `agy` program's `--settings` trusts the agent's folder and sets temet-work's status line,
which keeps the id of the agent's conversation (`docs/commands.md`); a scheduled session gets
only the trusted folder.

The `claude` program's `--settings` sets temet-work's status line. For a refiner, reviewer,
arbiter, investigator or analyst it also denies each command that puts a copy of a repository's code
on disk: `git clone`, `git worktree`, `git checkout`, `git switch`, `gh repo clone` and `gh
pr checkout`. Such an agent reads through temet-work and changes no code, and CI runs the
checks, so it has nothing to build. Claude Code refuses a denied command in every permission
mode, including `bypassPermissions`, and in any part of a compound command. Only an author
works in a checkout.

The gemini and opencode programs are written from each CLI's `--help` and its own code
(Gemini CLI 0.67.0, opencode 2.4.3), and each passes the harness contract. A second daemon
from #294's branch started an opencode investigator on `openrouter/~google/gemini-pro-latest`
with effort `high`, and its screen showed that model at that effort through OpenRouter. No
gemini agent has been started: its CLI has no version set on this machine. The agy program is
written from `agy --help` and `agy models` of Antigravity CLI 1.5.21 and from its recorded
screens, and it passes the harness contract.

A runtime from outside the repository, an `[[extension]]` of the family `runtime`, says what
it takes itself: the daemon asks it for its models, efforts and `permission` values when it
starts, and for each agent's program, through the subprocess bridge
(`docs/extensions.md`, "The subprocess bridge"). The example `tests/ext/runtime/nobby`
takes any model, the efforts `low` and `high`, and every `permission` value, and starts
`nobby-agent [--model M] [--effort E] --permission P [--session-id ID] TASK`.

How each `permission` value reaches each runtime:

| `permission` | `claude` | `codex` | `gemini` | `opencode` | `agy` |
|---|---|---|---|---|---|
| `default` | `--permission-mode default` | no flag: Codex's own configuration decides | `--approval-mode default` | nothing: opencode's own rules decide | no flag: Antigravity CLI's own mode decides |
| `acceptEdits` | `--permission-mode acceptEdits` | `--sandbox workspace-write --ask-for-approval on-request` | `--approval-mode auto_edit` | not taken | `--mode accept-edits` |
| `plan` | `--permission-mode plan` | `--sandbox read-only --ask-for-approval never` | `--approval-mode plan` | `--agent plan` | `--mode plan` |
| `auto`, built in | `--permission-mode auto` | `--approve-for-me` | `--approval-mode yolo` | every tool use allowed | `--dangerously-skip-permissions` |
| `dontAsk` | `--permission-mode dontAsk` | `--sandbox workspace-write --ask-for-approval never` | not taken | not taken | not taken |
| `bypassPermissions` | `--permission-mode bypassPermissions` | `--dangerously-bypass-approvals-and-sandbox` | `--approval-mode yolo` | every tool use allowed | `--dangerously-skip-permissions` |

- Codex: `--approve-for-me` keeps the workspace-write sandbox and sends each approval
  request to Codex's automatic review. With `--ask-for-approval never`, a command the
  sandbox does not allow fails and the model is told.
- Gemini CLI has no mode with a check of its own, as Claude Code's auto mode has, so `auto`
  runs as `yolo`, which approves every tool call. `--skip-trust` trusts the agent's folder
  for its session only, since with folder trust on in the person's settings a folder that is
  not trusted runs every approval mode as `default`.
- opencode's `mini`, the interactive command that takes a model, has no `--auto`. For `auto`
  and `bypassPermissions` the agent starts with
  `OPENCODE_CONFIG_CONTENT={"permissions":[{"action":"*","resource":"*","effect":"allow"}]}`.
  opencode adds that rule after its own rules and the person's, and in 2.4.3 the last rule
  that matches wins, so it also overrides a rule of the person's that asks or denies. With
  `default`, opencode 2.4.3's own rules allow every tool and ask before a `.env` file is read
  or a pinned skill runs. `--standalone` gives the agent a server of its own under its
  terminal, so its tools run with the agent's environment and the server reads that rule.
- Antigravity CLI's own `auto` mode asks before a command on a machine where its sandbox is
  missing, and nobody answers an agent's terminal, so `auto` starts it with
  `--dangerously-skip-permissions`, which approves every tool call. `--settings` holds
  `{"trustedWorkspaces":["FOLDER"]}`, which trusts the agent's folder for its session only
  and writes nothing to the person's `settings.json`.
- A `permission` a runtime does not take is refused: the daemon refuses the machine file at
  start and on each save, and `temet-work check` names it, with the permissions that runtime
  takes.

## Claude Code sandbox

To sandbox shell commands for authors, put this in the machine file.

```toml
[settings.author]
sandbox = true
sandbox_hosts = "crates.io, *.crates.io"
```

Use `[settings]` for every role or `[project.settings.author]` for one project's authors.
Only a person can set either key. With `sandbox` off, temet-work leaves the sandbox out
of `--settings`, so Claude Code's own settings still apply. Other runtimes keep their
usual behavior.

The default hosts are each repository's clone host and its subdomains, plus
`api.anthropic.com`. For example, a clone on `example.com` adds both `example.com` and
`*.example.com`. Separate extra hosts with spaces or commas. The first `sandbox_hosts`
value in the settings chain adds to those defaults. Use HTTPS for Git remotes.
Plain SSH cannot reach the remote through the sandbox proxy.

Sandboxed commands can write in the agent's work folder. An author can write in each
assigned worktree and its checkout's `.git` so it can commit. Claude Code merges sandbox
lists across settings files. A Rust project that needs a writable Cargo cache can add
`~/.cargo` to `sandbox.filesystem.allowWrite` in `.claude/settings.json`.
See [the security policy](../SECURITY.md#claude-code-sandbox) for the limits.

On Linux, install bubblewrap and socat on each machine that runs sandboxed agents.
`temet-work check` looks for `bwrap` and `socat` on the machine where you run it when
the machine file enables the sandbox for a Claude role. The daemon checks the same
requirements at startup and when you save the file. macOS uses Seatbelt.

## Runtime, model and effort

An agent's runtime, model and effort come from the `[[agent]]` its group names for its role
(`docs/configuration.md`, "Agents"). They are settings at the task level only: a person
sets one for one issue with `temet-work set`, and a refiner's plan may set `model` or
`effort` for the issue's author. `set` refuses one at any other level, naming the levels
that read it, and either file is refused when it names one. A value a person set before at
a project, area, milestone or global level is no longer read, and the daemon names each
one once at start, on standard error, as `temet-workd: no longer read, replaced by the
groups' agents in FILE: ...`.

An experiment can also give a role's runtime, model or effort to the issues its variant
reaches (`docs/commands.md`, "Experiments"). Its values come after the issue's own and before
the group's agent. An agent of a role on an issue runs:

- the issue's `runtime` for that role, else the experiment's runtime for the role, else the
  runtime of its group's agent;
- the issue's `model.<that runtime>`, else the issue's plain `model`, else the experiment's
  model for the role when the experiment names no runtime or names the one the agent runs,
  else its agent's model when it runs its agent's runtime;
- the issue's `effort`, else the experiment's effort for the role, else its agent's effort
  when it runs its agent's runtime.

For an author, a step up the escalation ladder (below) comes between a person's value and a
plan's: a value a person set for the issue wins over the step, and the step wins over the
plan's and the experiment's. Once a step has switched the author to another agent, the
plan's and the experiment's values give way to that agent's runtime, model and effort.

A `[[route]]` of the machine file that matches the agent takes the place of the project's
stage file and of the group's agent (`docs/configuration.md`, "Routes"). The order is then
a person's value for the issue, the escalation step, a plan's value, the experiment's, the
issue's own workflow, and the route's agent. The route's list stays the limit:

- Only a `runtime` a person set for the issue can name a runtime the route does not list.
  The route is then passed over. A runtime that it does list picks the first agent that
  runs it.
- A `model.<runtime>` never changes the runtime. One for another runtime than the agent
  runs is passed over, and so is a model or effort its runtime does not take.
- A `program` in the issue's own workflow picks among the route's agents. When none runs
  it, the stage's program, model and effort are passed over.
- An experiment's runtime, model or effort that the route cannot give holds the start, with
  the reason under Problems, so that its two arms stay comparable.
- A step up the ladder holds only while an agent of the route escalates to that agent. A
  step of effort alone never takes the author below the effort it would run without it.
- When routes give an issue's reviewers more than one runtime, `--role reviewer` needs the
  runtime in the key, such as `model.codex`. An `effort` that one of those runtimes does
  not take is refused.
- A session whose runtime the route no longer lists is not carried on.

`temet-work settings ISSUE` names what was passed over, and why.

A model's name means something to one runtime only, so a model never reaches an agent of
another one:

- `model.<runtime>`, such as `model.claude` or `model.codex`, is the issue's model for agents
  of that runtime.
- A plain `model` is recorded as `model.<runtime>` of the runtime the issue's agent for that
  role runs, or its author's when no role is named. With the author of `radar#44` on
  `claude`, `temet-work set radar#44 model opus` records `model.claude`. A refiner's
  `model: opus` is recorded the same way, and its plan keeps `model` as the refiner wrote it.
- A `model.<runtime>` that names another runtime than the one that agent runs is refused,
  naming the one it runs. With the author on `codex`, a plan's or a person's
  `model.claude` for the author is refused.
- A model or an effort that runtime does not take is refused, naming the ones it takes.

In the example under "Setting them", authors run Claude's `haiku` and reviewers Codex's
`gpt-5-codex`. `temet-work set radar#2 model opus` records `model.claude` for that issue: its
author runs `opus`, and its reviewer still runs `gpt-5-codex`.

`temet-work settings radar#44 --role reviewer` shows the runtime, model and effort the
issue's reviewer runs, and the agent they come from ("Seeing them", below).
`temet-work status` lists each value under the key it is recorded with, so a plain model
shows as `model.<runtime>`.

### Escalation

An issue that keeps going back to its author tends to fail the same way again if nothing
changes, so its author steps up a ladder, one step for each send-back from the second on:

1. The effort, one step along the efforts its runtime takes ("What each runtime takes",
   above), such as `low` to `medium`, up to `effort_cap` (`high` when no level sets one).
   A runtime that takes no `effort_cap` stops at its highest effort below `max`. An agent
   that names no effort steps straight to the cap.
2. Once the effort is at the cap, or above it, or the runtime takes no effort, the agent its
   agent's `escalate_to` names (`docs/configuration.md`, "Agents"), with that agent's runtime,
   model and effort, which may be another runtime and provider. This is the same where a plan
   gave the author a lighter model. When the group's agent names no `escalate_to`, an author
   running a plan's model goes back to the group's agent itself. A model from the stage, a
   workflow or an experiment stays, even when it differs from that agent's, and the ladder
   ends there. The same holds when the plan names the model the author would run without it.
   Builds before this rule sent an author back to its group's agent from any other model or
   runtime. A step one of them took stays on its issue after the upgrade, until a person's
   move or a reopen starts the ladder again.

Then the effort climbs again on the new agent, and so on up the ladder. Where it ends, with
no `escalate_to` left, nothing changes: the author fixes the issue as it runs.

- The first send-back never escalates: round 1 and its fix run what the group's agent, or
  the plan, says. Only an arbiter's ruling and a person's overturn of an approval escalate
  on a first send-back, since a judge has found the change wanting.
- A send-back the change did not earn never escalates and is not counted: a conflict with
  the branch it merges into, a pull request a person closed, a merge the code host refused.
  A review's block, a failed CI run, an arbiter's ruling and a person's overturn are counted.
- An effort a person set for the issue holds: the effort does not step, and neither does
  the agent. A runtime or model a person set holds the agent; the effort still steps.
- An author that runs cannot change what it runs, so a step stops it rather than telling it
  the fix. Its end does not count toward `starts`, nothing it sends for its step is taken,
  and a fresh author starts as the step says once it has ended, with the fix in its brief.
- A person's `temet-work move` of the issue, and a reopen in the tracker, start the ladder
  again.

Each step is kept with the issue as the loop applies the review, check or ruling that sent
it back, so a restart, which replays the event log, takes the same steps.

### Asking a reviewer for a verdict

Set `review_requests = 40` under `[project.settings.reviewer]` to override a global
budget for that project's reviewers. The normal settings order applies. Only a
person can set the budget. With no setting or no request count, the daemon sends
no prompt.

At 40 requests the reviewer can keep reading. The daemon queues a verdict prompt
when it sees 41 or more on its once-a-minute session read. Zero asks after the
first request. A busy reviewer gets the prompt between turns if the review is
still open.

Each reviewer seat in each review stage has its own budget. A new round starts
a new count. When the same session continues, the reader counts requests from
the start of the new review step. Requests made during a pause count toward
the limit. The daemon checks it on the next reading after the pause ends.
Replacing a reviewer or retrying in the same round cannot trigger a second
prompt for that seat.

### Keeping an author's context small

An author that holds every review round in one session re-reads all of them on each
request. temet-work#271's author did that across one night: its requests averaged 522,000
tokens of context, the largest 966,000, and it cost $225 at list prices, of which its Opus
subagents were $125. Three settings keep that down, and only a person sets them.

- `compact_at` is the size, in tokens, at which Claude Code compacts the agent's context.
  `[settings.author] compact_at = 300000` keeps each author request under about 300,000
  tokens.
- `subagent_model` is the model every subagent of the agent runs, such as `sonnet` under an
  `opus` author.
- `context_budget` counts one estimated token for every four bytes of the
  redacted stage prompt, rounded up. The 100 KiB brief limit still applies.
  A smaller budget cuts older steps and commits first. Use
  `temet-work brief ISSUE --stage STAGE` to see what fits.
- `fresh_at` decides what happens when a review round blocks. When the running author's
  latest reading (the context `temet-work status` shows for it, read once a minute) is at or
  over `fresh_at`, 200,000 tokens unless a level sets another, the author is stopped instead
  of being told the fix, and a fresh author starts with the issue, the plan, the pull requests
  and the review's points in its brief. Below it, or with no reading, as for a runtime the
  daemon cannot read, the round is typed into the running author as before. A block of the
  last round goes to an arbiter, and no author is replaced. A stage with `continues` starts a
  new session when the session it would carry on holds that much, or its size cannot be read.

The replaced author's end does not count toward `starts`, and nothing it sends for its step
is taken, as after an escalation step. The reading is not in the event log, so the decision
is logged as its own event, `AuthorRenewed`, with the author and its tokens, just before the
review's verdict; a restart replays it and comes to the same place.
`temet-work status` ends the issue's line with its last step, as `author effort high
(escalated at round 3: review block)`, `temet-work issue` lists every step under
`Escalations:` and marks the author's agent or effort that a step set in its `Roles:`, and
`temet-work settings ISSUE --role author` names the step that set the effort, model or
runtime.

A refiner keeps its group's agent for the author unless every check of its plan is
mechanical, self-contained and unambiguous; then it may set a lower `effort` or a lighter
model the runtime takes, which round 1 runs. It never raises them ahead of time: the ladder
does that when a change fails.

How many issues a group refines at once stays on the group: it is how much the group
takes on, not how a piece of work is done. So do `queue_low` and `investigate_every`, which
say when the group starts an investigator (`docs/configuration.md`).

An investigator works for its group and on no issue. Its runtime, model and effort are its
group's investigator agent's, and its other settings (`runner`, `machine`, `permission`,
`remind_after`, `reminders`) are read at the project level of the first repository the group
covers: its first project, else the first project of its first area. `investigate` is read
at each project's level, for that project's lines, so one at a task or milestone level is
refused (The settings, above). A task or milestone value of one of the other settings
reaches no investigator.

## Work reported under Problems

Set these limits in the project's `.temet/flow.toml`. The defaults are shown here.

```toml
[project]
session_requests_per_hour = 200
review_rounds = 3
worktree_gb = 50
```

| Setting | What counts |
| --- | --- |
| `session_requests_per_hour` | Observed model requests in a live session in the hour ending at its last reading. The starting instant is excluded. |
| `review_rounds` | Completed rounds in one review stage of an open issue. Reviewers judging the same work in a round count once. |
| `worktree_gb` | Allocated space in a held author worktree, in decimal gigabytes. |

Each value must be a non-negative integer. Zero reports any positive reading.
An invalid value appears under Problems and only that limit falls back to its
default. These settings control reporting. They do not change which stages run,
stop an agent or limit review rounds.

Once a minute, a reading strictly above its limit opens a problem. It clears at
the next check within the limit, when the work ends or when the limit changes
to cover the reading. A worktree the machine could not measure is marked
unavailable. If a failed read leaves an older reading over its limit, the
problem gives its age after five minutes.

`temet-work health` and the issue's detail show the readings even within limits.
A resumed session carries its previous requests forward. Each step retains its
last observation. Adding the totals of those steps would count earlier requests
twice. A missing count means the runtime or the session records could not
supply it. See [the session readings](privacy.md) for what the readers can count.

## Accounts

`account` lists the accounts, by the ids of the machine file's `[[account]]` entries, that an
agent may start under, first to last. The machine file takes a list (`account = ["work",
"home"]`) or one name; `temet-work set` takes the names with commas between
(`temet-work set rota account work,home`), and the value is kept that way. Only a person sets
it, at any level, for every role or for one (`[settings.reviewer]`, `--role reviewer`).

`account.<runtime>`, such as `account.codex`, is the list for agents of that runtime. At each
level, from the task outwards, the role's own value comes before the value for every role,
and `account.<runtime>` before plain `account`; the first value found is the list. Of it,
the agent keeps the accounts of its own runtime and machine, so one plain `account` can list
both Claude Code and Codex accounts. A value that names an account the machine file does not
declare is refused, and so is an `account.<runtime>` that names an account of another runtime.

The agent starts under the first of those accounts. While that account is at a usage limit the
start waits, and an agent that met the limit is sent `continue` later ("An agent at its usage
limit" in `docs/commands.md`). With no account left, the agent starts on the daemon's
own sign-in. `docs/configuration.md`
("Accounts") says how an account is declared and signed in.

## Variants

`variant` names the corpus variant an agent runs, by the id of the machine file's `[[variant]]`
entry: pieces of the instructions its runtime loads and of its stage brief, added, replaced or
withheld for that agent and no other ("Variants" in `docs/configuration.md`). It is read per
role at every level, the nearest first and a role's own value before the one for every role,
as `account` is. Only a person sets it. A value that names a variant the machine file does not
declare is refused. A resumed session carries on only under the variant its lost agent ran;
when the variant changed, in its id or in any piece's text, the next agent starts fresh. With no
`variant`, nothing changes. An experiment can give a role a variant on a share of a
project's new issues, at the experiment level, under the issue's own value
(`docs/commands.md`, "Experiments").

## Warm sessions

With `warm = true` a project keeps one warm session for each session stage of its flow. A warm
session reads the project's standing documents and stops. The stage's agents then start as forks
of it, so they do not each read those documents first. It is off unless you set it:

```toml
[[project]]
id = "watch"
repo = "github:ankh-morpork/watch"
path = "/srv/watch"

[project.settings]
warm = true
warm_life = 60
```

Saving the file applies both settings at once, as does `temet-work set watch warm true`.
`temet-work warm watch --off` turns warm sessions off. A warm session that is still reading then
is stopped.

Turning `warm` on starts one warm session for each session stage, each of which costs money.
After that a stage gets a new one only when:

- an agent of the stage started fresh after the last one went cold or failed, or
- a person ran `temet-work warm watch plan`.

Age alone starts none. An agent whose stage has no warm session ready starts fresh at once and
waits for nothing.

A warm session goes cold `warm_life` minutes after it started. An agent forks it only when all
of these are the same for both: the project, its repository and checkout, its stage file, the
machine, the runtime, the account and the model. An agent that resumes a session of its own,
runs a corpus variant, or works on an issue of an area starts without it. So does an agent whose
issue names another model or runtime.

The agent keeps its own brief, role file, permission, effort, sandbox and settings. It reads the
files in its own work folder, and may read a file again that changed since the warm session read
it.

Claude Code is the one runtime that forks a session. Agents of Codex, Gemini CLI, opencode,
Antigravity CLI and of an `[[extension]]` start fresh, and their stages get no warm session.

The session runs in the project's readers' folder on the machine its stage's agents run on. It
takes one of the machine's `sessions` while it runs. It does not start while the daemon is held,
the machine is full or low on disk, or its account is paused. One that has not finished after 15
minutes is stopped and counts as failed. When an agent cannot fork a warm session, that agent
starts fresh and the warm session is not used again.

A warm session can read files in its folder and do nothing else. It has no shell, no editing
tools, no subagents, no web access and no MCP servers, and loads none of your own plugins, hooks
or instructions. It signs in as the stage's agents do.

## Which machine an agent runs on

`machine` takes a machine's name: `local` for the daemon's own machine, the `machine` of
a project's `[[project.checkout]]`, or, where several daemons share a database, the name of
the machine whose daemon is to work the issue. There `local` means the machine the issue is
worked from. It limits an author to the folders on that machine, and
names the machine any other agent runs on. Unset, it limits nothing, and an agent other than
an author runs on the daemon's machine. It picks an author's folder, and the checkout's own
entry still says where that is (`docs/configuration.md`).

- An author takes a free folder on its machine. With none free, the issue stays ready and
  holds no folder, and its author starts when one is released. A free folder on another
  machine does not start it. An issue across several repositories takes one there in each
  of them, or none.
- An author with no machine set leaves a free folder to a ready issue pinned to that
  folder's machine when another folder is free, and takes the first free folder in id
  order otherwise. The other folder has to be one that no such issue could use. Free
  folders are not counted against pinned issues: when those issues could use every one,
  the author takes the first, even if another machine has two free for one of them. A
  ready issue here is one whose dependencies are done and that waits only for its author.
  Pinned issues of every group count, since a folder serves every group that works its
  project. An unpinned issue never waits because of this: with one folder free, the
  higher-ranked of the two takes it.
- A refiner, reviewer, arbiter or investigator holds no folder and never waits for one,
  so an author that holds every folder of the project keeps none of them from starting. It
  runs on its machine in a folder for its project. An investigator's project is its group's
  first repository. On a machine with a checkout of the project, the folder is the worktree
  `readers` in the checkout's worktrees folder (`.claude/worktrees/readers` unless the
  project's stage file sets `worktrees`), at the head of the default branch, made and
  refreshed before each such agent starts. Elsewhere it is an empty folder, `readers/PROJECT`
  beside the event log, which the daemon never empties. No author is given it. On another
  machine the daemon makes it there, at that machine's path, before the agent starts, so that
  machine's user must be able to make that path. The agents of one project on one machine share the folder. A machine the terminal service cannot reach fails the start, which is listed under
  Problems; a fresh agent is started a minute later.
- A refiner, reviewer or arbiter is told in its brief, and a reviewer again on each later
  round, not to switch the folder's branch or change any file in it. It makes no checkout
  or clone, builds nothing and runs no tests: CI runs the checks on every pull request. It
  reads with `temet-work change`, `show`, `search` and `ci` (`docs/commands.md`, "Reading
  code and CI"). In a shared checkout it also reads the files there, which hold a recent
  head of the default branch, with the project's own tools and agents; `show` and `search`
  read the latest head, and a pull request with `--at ISSUE`. A refiner reads the code its issue
  touches at the head of the repository's default branch, in each of an area's repositories
  the change may touch. A reviewer and an
  arbiter judge the evidence the author gives in the pull request; where a check's test or
  a run's evidence is missing, or does not show what the check states, the check does not
  hold, and they ask the author for it rather than produce it.
- An author that already holds a folder keeps it when the setting changes. The new value
  applies the next time a folder is picked.
- A name no checkout uses is accepted, because a checkout may be listed later. An empty
  value is refused.

To run authors on a Mac while reviewers stay on the daemon's machine, name both roles:

```
temet-work set radar --role author machine mac
temet-work set radar --role reviewer machine local
```

A value for every role at a nearer level, such as `temet-work set radar#44 machine mac`,
moves that issue's reviewer too, because the task is asked before the project (Roles,
above).

`temet-work status` lists each issue whose author waits for this under Waiting, as
`radar#44 waiting for a work folder on mac`. Only authors wait for a folder. The line says
when the project has no folder on that machine at all, which is how a misspelt name
shows.

## Setting them

In the machine file, `[settings]` at the top is the global level, each project, area and
milestone can have its own table, and a table named for a role holds that role's values:

```toml
# ~/.config/temet-work/config.toml
[settings]
permission = "auto"  # what an agent's runtime lets it do without asking: auto, or another mode docs/settings.md lists for each runtime

[settings.reviewer]
remind_after = 20  # minutes an agent its issue waits on may sit idle before it is reminded

[[project]]
id = "radar"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/radar"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/radar"  # the person's own checkout of the repository on this machine
authors = 2  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[project.settings]
sync_every = 120  # seconds between reads of a project's issues

[[milestone]]
of = "radar"  # the project or area whose tracker names the milestone
name = "Clacks rework"  # the milestone, as its tracker names it

[milestone.settings]
starts = 5  # agents of one role that may end on one issue before the loop gives up on it

[[agent]]
id = "quick"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "haiku"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "low"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "coder"  # a short name the groups' roles use
runtime = "codex"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "gpt-5-codex"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "watch"  # a short name
projects = ["radar"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
refining_at_once = 2  # how many issues it refines at once
agent = "quick"  # the [[agent]] each role it runs is started as
agents = { reviewer = "coder" }  # an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst
```

`tests/configuration/documented_example.rs` loads this example and checks the program each role starts.

In the project file, its tables give the project level, and the tables under a
`[[milestone]]` give that milestone's:

```toml
# .temet-work/config.toml
[merge]
how = "rebase"  # how a pull request merges: squash, merge or rebase

[[milestone]]
name = "Clacks rework"  # a milestone, as the tracker names it; the tables under it give its issues their own checks and merge

[milestone.merge]
how = "merge"  # how a pull request merges: squash, merge or rebase
```

A review has no rounds to set. A reviewer's block goes to the arbiter at once, and the
arbiter's ruling is final. A file that still gives `[review] rounds`, from before this
changed, loads with one problem line saying the key is ignored.

By command, the same way a person or an agent runs any other:

```
temet-work set radar#44 model opus
temet-work set radar --role reviewer remind_after 30
temet-work unset radar#44 model
temet-work settings radar#44 --role author
```

A refiner can set task-level values in its plan, as a `settings:` map next to `checks:`,
of settings read at the task level, such as a stronger model for an issue it judges hard.
That is a decision like any other: recorded as set by the refiner, and open to overturning
with `temet-work set`. A refiner can set and unset the task level of the issue it is
refining, and only while that issue is refining: once its plan is in, a `set` or `unset`
from it is refused with the stage the issue is at. No other agent can set anything, and a
wider level is a person's.

A refiner's `model` and `effort` are for the author. How hard the code is to write is what
the refiner judges; how strong the review is belongs to the person, so the models and
efforts of reviewers, arbiters, refiners and investigators are a person's to set. A value
from a plan, or from a refiner's `set` with no role or with `--role author`, is recorded for
the author, and its `unset` removes the author's value. A `set` or `unset` of either that
names another role is refused. The refiner's other keys, such as `merge` or `starts`, are
recorded for every role. All of this holds for `model.<runtime>` as for `model`.

A person overturns the refiner's value with a `set` on the task that names no role, such
as `temet-work set radar#44 model haiku`: it holds for every role, and the refiner's value
for the author is dropped. A person's `unset` with no role drops it too, so the author
takes its agent's model. A value a person set with `--role author` stays.

These settings only a person sets, at any level and for any role they take. An agent's
plan, `set` or `unset` that names one is refused with the reason, and a refused plan is
not recorded:

| Key | Why only a person sets it |
|---|---|
| `runtime` | each runtime maps `permission` to flags of its own, and one it does not take starts it as its `default` row ("What each runtime takes"), so the runtime decides what an agent may do without asking |
| `runner` | it follows from the person's machines, not from the issue, and a value for one issue replaces the one a person chose for a role |
| `permission` | it decides what every later agent on the issue may do without asking |
| `sandbox`, `sandbox_hosts` | they control where later agents' commands can write and which hosts they can reach |
| `ci` | `false` takes the CI gate off the code the issue's own author writes, in every repository the issue changes |
| `merged_by` | `person` puts a human approver between an agent's change and the default branch, and `daemon` takes that approver away, in every repository the issue changes |
| `effort_cap` | it decides how hard, and so how dearly, every later author on the issue may be made to think |
| `compact_at` | it decides how much context every later agent on the issue carries into each request, and so what each request costs |
| `subagent_model` | it decides the model, and so the cost, of every subagent of every later agent on the issue |
| `context_budget` | it sets how much context later sessions receive |
| `fresh_at` | it decides whether every later review round on the issue goes to the author that holds all the earlier ones, and so what each fix costs |
| `review_requests` | it decides how many model requests a reviewer gets before the loop asks for its verdict |
| `trial_issues` | it decides how long a rule an agent did not choose is tried on later agents, and what its outcome is measured against |
| `replay_budget` | it decides what agents a replay starts may spend |
| `investigate` | it is text written into every later investigator's brief |
| `case_test` | it is a command the daemon runs on the machine |
| `setup` | it is a command run in every checkout before its author starts |
| `brief` | it is text written into every later brief of that role |
| `webhook_channel` | it decides who carries the repository's events, and whether the project is read on a timer |
| `notify` | it decides where what happens to the project's issues is sent, outside the daemon's machine |

The project file is a person's too: `temet-work ready` refuses an author's pull request that
changes a file under `.temet-work/`, and the merge refuses one that a commit pushed after the
ready made so (`docs/configuration.md`, "The project file").

A log written before agents were refused may hold one of these set or unset for an issue by
an agent. The daemon reads such a log and leaves that change out, so the issue takes the
value of the next level, or the built-in one, and `temet-work settings` does not list the
agent's.

Likewise, a log written before a refiner's `model` was the author's may hold one set for
an issue for every role, which is read as the author's, or for another role, which is left
out.

A log written before a role was refused on a setting that takes none may hold one set for a
role. It never had an effect, and the daemon reads the log and leaves it out, so neither
`temet-work settings` nor `status` lists it.

A log written before models were keyed by runtime holds plain models as `model`. The daemon
puts its build's runtimes in the world before it replays the log, and binds each plain
`model` there, set or unset, to the runtime that was global at that point in the log, or to
the build's default when none was set. `temet-work status` then lists each under
`model.<runtime>`.

Every change, from a file, a command or a plan, is a `SettingSet` or `SettingUnset` event in
the log with who made it: `file` for the machine file, `project file`, `person`, or the
agent's id. A later event overrides an earlier one at the same level, role and key, so
replaying the log gives the same settings. A value that names a runtime or runner this build
does not have, or a `model.<runtime>` for such a runtime, is refused when it is set, with the
ones the build has listed, and the daemon does not start with one in the machine file. A
build with no default runtime or runner, and no global value for it, does not start either.

Milestones are written `project:Milestone name` or `area:Milestone name`, in the commands
and in the listing; in the machine file, `of` and `name`, and in the project file, `name`. An
issue is matched to its milestone through the tracker's milestone field.

Before an automatic stop, the runner asks an author with uncommitted files or
unpushed commits to commit and push once. It stops the session when the branch
has the commits or `unpushed_wait` minutes have passed, whichever comes first.
A person's `temet-work stop` skips this wait.

`remind_after` is in minutes, `sync_every` and `ci_every` in seconds. An account outage
also waits `remind_after` between recovery attempts, using the value for the agent whose
failed turn started that wait.

## Seeing them

`temet-work settings TARGET` lists every setting in effect there and the level that set it:

```
radar#44, author
  runtime     claude  agent quick of group watch
  model       opus    task, set by refiner-3
  effort      low     agent quick of group watch
  runner      herdr   built in
  permission  auto    global
  merge       rebase  project, set by project file
```

For one issue, the listing shows the runtime, model and effort its agent of that role runs:
a value the issue sets, else an experiment's, read as `experiment N`, else its group's
agent's, read as `agent ID of group GROUP`. A `brief` or `variant` an experiment gives
reads as `experiment N` too. For a project or a wider target it shows none of the three,
since each group's agents say what runs there.

The listing says "set by" for everything except a value from the machine file, which reads
as its level alone. `temet-work issue` shows the same for the role at work on the issue.
The MCP server offers `settings` at the read level and `set` and `unset` at the act
level. `temet-work status` lists every value with the level it is set at and who set it.

In both listings the value column is as wide as the longest value in it. A value of several
lines, or of more than 40 characters, stays out of it and widens no row: its key's line
keeps the source and leaves the column empty, and the whole value follows, line by line,
indented six spaces:

```
radar#44, author
  permission   auto    global
  investigate          project, set by person
      The clacks towers belong to the Grand Trunk:
      ask before changing them.
  merge        rebase  project, set by project file
```

Spaces at the end of such a line are not printed.

## In the code

- The core keeps each level's values, built from `SettingSet` events, and one resolver
  (`World::resolve`) answers "what is this setting for this issue and role, and which
  level set it". Parts ask the world for a setting instead of reading their own fields
  or constants.
- One table, `KEYS` in `crates/model/src/files.rs`, holds every key of both files with its
  comment, and the setting each gives a value to. `files::home` names a setting's one file
  and key, and `files::misplaced` is the refusal of a key in the other file. A test walks
  every setting and finds it in one file only, except `runtime`, `model` and `effort`, in
  neither.
- Each setting's `Spec` says whether it is read per role (`per_role`). `World::resolve`
  drops the role for one that is not, so the listings and the parts get the same answer.
  `tests/configuration/settings.rs` fails when a reader passes a role the `Spec` does not allow for, or
  passes none for a setting that takes one.
- Each setting's `Spec` says the levels it is read at (`levels`). `set`, the plan check
  and the machine file refuse it at any other (`check_level`), and `World::resolve`
  passes those levels over, so the listings and the parts get the same answer. `unset`
  does not check the level. `tests/configuration/settings.rs` fails when the table's Read at column and
  the `Spec`s disagree.
- Each setting's `Spec` says whether an agent may set it: `May`, `ForAuthor` (a refiner
  may, for the author only: `model` and `effort`) or `MayNot`. The plan check, `set`,
  `unset` and the replay of a log all read that, so a new key has to say which it is.
- `World::chosen` gives an agent its runtime, model and effort: the issue's value, else the
  experiment's variant for the role (`World::experiment_value`), else the agent of the route
  that matches (`crates/world/src/route.rs`), else the stage's, else the group's agent's for
  the role. `World::resolve` answers a `brief` or `variant` an experiment gives at the
  experiment level, under the task.
- A part reports the services in its build and its default one; the daemon puts them in
  the world before it replays the log (`temet_work::start`), which is how a value naming a
  service the build lacks is refused, and how an older log's plain model finds the build's
  default harness. The
  harness part runs the runtime the loop names in the agent's brief (`Brief::runtime`),
  else the build's default, and the runner part picks its service by `runner`. The
  harness part's `runtime` choice carries what each runtime takes (`Harness::takes`,
  "What each runtime takes", above). The build has five harnesses: `claude`, `codex`,
  `gemini`, `opencode` and `agy`; each runtime `[[extension]]` the daemon started is a sixth
  or more, through `bridge::harness`.
- Every part is tested with two services compiled in at once, so "the first one wins"
  cannot come back unnoticed.
- A value in a file does not overwrite one a person or an agent has set since, and a value
  taken out of the file is unset again.

## Decided, open to change

- A group names the agent each of its roles runs as, which gives the runtime, model and
  effort; every other setting comes from the chain. A group decides which work it takes and
  who does it; the chain decides how that work is done.
- Within a level the role comes first; across levels the nearer level comes first.
- Runtime, model and effort are read at the task level only, with the groups' agents below
  it (decision 125), and an experiment's variant between the two. A plain `model` for one
  issue is recorded for the runtime that issue's agent runs, so a refiner's `opus` never
  reaches a Codex author as a Claude model.
- A logged value at a level that does not read its setting stays in the world, and the
  resolver passes it over. Dropping it at replay, as a role's value of a setting that
  takes no role is dropped, was left out: `status` would not show it, and a person could
  not remove it with `unset`.
- An older log's plain `model` replays as the model of the runtime that was global at that
  point. Binding it to the role's runtime was left out: the global one is the runtime it was
  read for when it was written, and the role's would hand a refiner's Claude model to a
  Codex author.
- Only a person sets `runtime`. Each runtime maps `permission` its own way, and one that
  does not take a value starts as its `default`, so an agent that chose the runtime could
  undo what a person set there. Refusing the change only when the runtime named does not
  take the `permission` in effect was left out: a refiner's value would still replace the
  runtime a person chose for authors, and every later change of `permission` would need
  checking again.
- Only a person sets `runner`. Which runner starts an issue's agents follows from the
  person's machines, not from the issue, and a value for one issue replaces a runner a
  person chose for a role.
- Only a person sets `ci`. `ci = false` takes the CI gate off the code the issue's own
  author writes, in every repository the issue changes, so no agent decides it.
- Only a person sets `setup` and `brief`: one is a command run in every checkout, the other
  text in every later brief of a role.
- Only a person sets `merged_by`. `person` puts a human approver between an agent's change
  and the default branch, and `daemon` takes that approver away, in every repository the
  issue changes. Under `person` the issue waits in merging, `status` names the pull request
  to merge, and a person merges when they judge it fit: the daemon's wait for the main
  pipeline between repositories does not apply. A closed pull request goes back to the
  author, and a new commit sends the issue back to review.
- An agent may still set `merge`. It takes only `squash`, `merge` or `rebase`, is applied
  after review and CI have passed, runs nothing, and changes only the shape of the history
  on `main`.
