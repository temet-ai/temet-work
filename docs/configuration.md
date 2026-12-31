# Configuring temet-work

This document is for setting up a project for temet-work: the two files it reads, what each
key in them does, and example setups to start from.

| File | Where | What it holds |
|---|---|---|
| The project file | `.temet-work/config.toml` in the project's repository, read at the head of its default branch | What is true of the project on any machine: where its issues are, whether its CI decides a merge, how it merges, its review rounds, the command that sets up a checkout, and the project's own text for each role's brief |
| The machine file | `$XDG_CONFIG_HOME/temet-work/config.toml` (`~/.config/temet-work/config.toml`), or `temet-workd --config FILE` | What is true of this machine: where each project's checkout is and how many authors work in it, the agents that can run here, the groups that divide the work, the areas, and how this daemon runs agents |
| Worktrees | `worktrees/<project>/<n>` beside the event log (`~/.local/state/temet-work/worktrees/rota/1`) | The git worktrees temet-work makes for authors, and removes |
| The database | A PostgreSQL database, whose address `temet-work database start` or `use` saves, or the machine file's `[store] database` names ("The database", below) | Everything the daemon did, and the state that made, which the daemon loads at start |
| State folder | `$XDG_STATE_HOME/temet-work/` (`~/.local/state/temet-work/`), the folder of `temet-workd --log FILE` | The worktrees, the readers' folders and the copies of repositories; `events.jsonl` there is the event log daemons kept before the database, which `temet-workd import` moves into it |

The project file lives in the repository so that everyone who works on the project gets the
same values. The machine file stays on the machine because its checkout paths, author
counts, agents and groups are true of that machine and differ on the next.

Each key of both files has a one-line comment saying what it does. The files `temet-work add`
writes, the desktop app's Add project screens and every example below show the same comment
beside each key.

## Adding a project

`temet-work add` adds a repository that exists, given as its folder on this machine or as
its name on the code host:

```sh
temet-work add /home/vimes/src/rota
temet-work add github:ankh-morpork/rota
```

It reads what the repository says: the code host and the tracker from its remote, whether it
has CI, and a setup command from its lock file. It asks what the repository and its flags do
not answer, such as how many authors work at once and which group takes its issues
(`docs/commands.md` lists each question). When the default branch has no
`.temet-work/config.toml`, it opens a pull request that adds one, and it writes the project's
entry into the machine file. `--print` writes nothing and prints both files.

`temet-work new` makes a new repository on the code host, commits `.temet-work/config.toml`
as its first commit in a new checkout and pushes it, and writes the machine entry, asking the
same questions. `temet-work check` reads both files and says what would run, starting nothing.
`docs/commands.md`, "Adding a project", has each command's questions and flags.

In the desktop app, Add project asks the same questions in the same order, with each key's
comment as its help, and the daemon writes the same two files as `temet-work add` would for
the same answers.

You can also write both files by hand from the setups below.

## Example setups

### temet-work itself

temet-work is written in Rust. Its issues and its CI are on GitHub. Its checkouts need no
setup, since `cargo` fetches what it needs as it builds. This is its own project file:

```toml
# .temet-work/config.toml
[project]
tracker = "github"  # the tracker that holds its issues, by its id in this build; the code host's own tracker when left out

[checks]
ci = true  # true: the project's own CI decides whether a pull request may merge; false: it has none, and the reviewer runs the plan's checks

[merge]
how = "squash"  # how a pull request merges: squash, merge or rebase

[briefs]
refiner = ".temet-work/briefs/refiner.md"  # a file in the repository whose text is added to this role's brief
author = ".temet-work/briefs/author.md"  # a file in the repository whose text is added to this role's brief
reviewer = ".temet-work/briefs/reviewer.md"  # a file in the repository whose text is added to this role's brief
arbiter = ".temet-work/briefs/arbiter.md"  # a file in the repository whose text is added to this role's brief
investigator = ".temet-work/briefs/investigator.md"  # a file in the repository whose text is added to this role's brief
```

A refiner, author, reviewer and arbiter are told what the project's stage file,
`.temet/flow.toml`, and the role files it names say for their stage, and a project with no
stage file runs on the default set in `stages/default/` (`docs/architecture.md`, "Where a
stage's instructions come from"). The files under `[briefs]` still parse, but only the
investigator's is added to a brief.

If neither temet-work nor TemeT's workflow driver reads a key in a `[[stage]]` table,
`temet-work status` lists the stage name and key under Problems. The other keys still
apply. For example, correct `chek` to `check` on a merge stage to enable its check.

On the machine that works on it, four authors work at once, each in a worktree of the
checkout. One group refines, authors, reviews and arbitrates the issues in milestone `Next`,
and runs no investigator. Its refiners run Claude's `opus` and its other roles `sonnet`:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "temet-work"  # a short name, used in issue ids such as rota#12
repo = "github:temet-ai/temet-work"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/temet-work"  # the person's own checkout of the repository on this machine
authors = 4  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "sonnet"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "sonnet"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "opus"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "core"  # a short name
projects = ["temet-work"]  # the projects it takes issues from
milestones = ["Next"]  # the milestones it works through, first to last; every issue when left out
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
refining_at_once = 5  # how many issues it refines at once
agent = "sonnet"  # the [[agent]] each role it runs is started as
agents = { refiner = "opus" }  # an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst
```

### A Python project with its own CI

`rota` is a Python project on GitHub. Its own CI checks each pull request and deploys each
merge. Each checkout needs `uv sync` before code in it runs:

```toml
# .temet-work/config.toml
[checks]
ci = true  # true: the project's own CI decides whether a pull request may merge; false: it has none, and the reviewer runs the plan's checks

[checkout]
setup = "uv sync"  # run in each checkout before an author starts there, such as uv sync; nothing when left out

[merge]
how = "squash"  # how a pull request merges: squash, merge or rebase
```

`tracker` is left out, so its issues are GitHub's, where its code is. temet-work merges a
pull request once the review approves and the project's CI passes. Its CI then deploys, and
the issue is done. Before an author starts in a
worktree, temet-work runs `uv sync` there, and the author starts only once it exits 0.

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 3  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "watch"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
agent = "deep"  # the [[agent]] each role it runs is started as
```

### A project worked in its main folder

With `authors = "main"`, one author works in the person's own checkout, at `path`, and
temet-work makes no worktree for authors. The project's readers on that machine still run
in a worktree of that checkout, `.claude/worktrees/readers` (under the stage file's
`worktrees` folder), which temet-work adds to the checkout's list of worktrees, keeps out of
the checkout's `git status` and fetches into, so the fetch updates the checkout's `origin/*`
refs:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = "main"  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "watch"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
agent = "deep"  # the [[agent]] each role it runs is started as
```

An author starts there only while `git status` shows nothing uncommitted and the checkout is
on its default branch. Otherwise the issue waits, and `temet-work status` says why, such as
`3 uncommitted files` or `on branch fix-clock, not main`. So you can keep working in the
folder yourself: while you have changes there, no author starts.

temet-work never resets, cleans, stashes or switches the folder, with one exception: after
the issue's pull request merges, or its tracker closes the issue (as when you merge the pull
request on the code host yourself), it switches the folder back to the default branch when
nothing there is uncommitted, so the next author can start. It does so only when the folder
was made ready for that issue, so a checkout on your own branch whose issue never started is
not touched, and only once that issue's author has ended, so the branch is never switched
under an author still at work. Until then no other issue's author is given the folder, and
`temet-work status` lists it under `Switching back`. A switch back that fails is listed under
Problems and tried again a minute later. The project's `setup`, when it has one, runs there
before each author, as in a worktree.

### Groups that only refine or only research

A group does only the stages its `does` names. Here `planning` writes the plans of the issues
in milestone `Next` and stops there, `build` authors, reviews and arbitrates every issue of
`rota` once it has a plan, and `research` reads the project and files issues when there is
too little work left:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 2  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "quick"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "sonnet"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "planning"  # a short name
projects = ["rota"]  # the projects it takes issues from
milestones = ["Next"]  # the milestones it works through, first to last; every issue when left out
does = ["refine"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
refining_at_once = 3  # how many issues it refines at once
agent = "deep"  # the [[agent]] each role it runs is started as

[[group]]
id = "build"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
agent = "quick"  # the [[agent]] each role it runs is started as
agents = { reviewer = "deep" }  # an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst

[[group]]
id = "research"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["investigate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
queue_low = 4  # below how many open issues it starts an investigator; 0 for never
agent = "deep"  # the [[agent]] each role it runs is started as
```

`planning` starts refiners only. An issue it has planned stays ready until `build` takes it,
and from then on `build` holds it. `build` never takes a new issue to refine, so an issue
outside `Next` waits unrefined: no group refines it. `research` starts investigators only.
It counts the open issues of `rota`, whichever group holds them, and starts an investigator
when fewer than 4 are open. "Groups and stages", below, has the rules.

Here research means the investigator's work, which reads the project and files an issue for
each piece of work it finds. A group that writes findings instead of issues would need a
role temet-work does not have.

### Agents on `claude`, `codex`, `gemini` and `opencode`

An agent is a runtime, a model and an effort. Each role a group does names one. Here plans
and arbiters' rulings come from Claude, code from Codex, reviews from Gemini, and the
investigator reaches OpenRouter through opencode:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 3  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "coder"  # a short name the groups' roles use
runtime = "codex"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "gpt-5-codex"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "gem"  # a short name the groups' roles use
runtime = "gemini"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "gemini-2.5-pro"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model

[[agent]]
id = "wide"  # a short name the groups' roles use
runtime = "opencode"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "openrouter/openai/gpt-5.2"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "watch"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate", "investigate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
agents = { refiner = "deep", author = "coder", reviewer = "gem", arbiter = "deep", investigator = "wide" }  # an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst
```

The `gemini` agent has no effort, because Gemini CLI takes none. "Agents", below, says what
each runtime is started with.

## The project file

`.temet-work/config.toml` is read from the head of the project's default branch, through the
code host's copy of the repository (the one `temet-work show` reads), at start and each time
that head moves. A pull request that changes the file has no effect until it merges. A
project whose default branch has no such file runs with every key's default.

Every key may be left out. This example has each of them:

```toml
# .temet-work/config.toml
[project]
tracker = "jira"  # the tracker that holds its issues, by its id in this build; the code host's own tracker when left out
tracker_project = "WATCH"  # the tracker's name for the project, such as a project key; the repository's name when left out

[checks]
ci = true  # true: the project's own CI decides whether a pull request may merge; false: it has none, and the reviewer runs the plan's checks

[checkout]
setup = "pnpm install --frozen-lockfile"  # run in each checkout before an author starts there, such as uv sync; nothing when left out

[merge]
how = "rebase"  # how a pull request merges: squash, merge or rebase
by = "person"  # who merges an approved pull request: daemon, or person, who merges it on the code host

[investigate]
focus = "The clacks code under clacks/ belongs to the Grand Trunk team: file nothing there."  # lines added to the investigator's brief, such as parts of the code another team owns

[briefs]
reviewer = ".temet-work/briefs/reviewer.md"  # a file in the repository whose text is added to this role's brief

[[milestone]]
name = "Hogswatch release"  # a milestone, as the tracker names it; the tables under it give its issues their own checks and merge

[milestone.merge]
how = "merge"  # how a pull request merges: squash, merge or rebase
```

| Key | Where it is used | Left out |
|---|---|---|
| `[project] tracker`, `tracker_project` | The tracker the project's issues are synced from, and its name for the project ("Jira", below) | The code host's own tracker and the repository's name |
| `[checks] ci` | Whether a pull request waits for the project's CI before it merges ("CI and merging", below) | `true` |
| `[checkout] setup` | Run in each worktree, or the main folder, before an author starts there ("Where authors work", below) | Nothing runs |
| `[merge] how` | How the code host merges a pull request: `squash`, `merge` or `rebase` | `squash` |
| `[merge] by` | Who merges an approved pull request whose checks pass: `daemon`, or `person`, who merges it on the code host ("CI and merging", below) | `daemon` |
| `[review] rounds` | Ignored with a problem line. Set `rounds` on each review stage in `.temet/flow.toml` | |
| `[investigate] focus` | Added to each investigator's brief under the project's name | Nothing added |
| `[briefs] ROLE` | The file whose text is added to that role's brief, for `investigator`; `refiner`, `author`, `reviewer` and `arbiter` take their text from the stage file `.temet/flow.toml` instead, and theirs is read but added to no brief | Nothing added |
| `[[milestone]]` | `name`, and `[milestone.checks]` and `[milestone.merge]` for that milestone's issues | The project's values |

A brief file is read from the default branch with the config, and the investigator's text is
added to its brief under the project's name, within the brief's byte limit (`docs/commands.md`,
"What a brief holds"). The
agents read the repository's `AGENTS.md` or `CLAUDE.md` themselves, so a brief file is for
what a role needs on top of that. Authors do so in their work folder, and readers in the
checkout they share on a machine that has one ("Where authors work", below). A reader on a
machine with no checkout of the project runs in an empty folder and reads none of them.

The file's values are settings (`docs/settings.md`), recorded as set by `project file`.
`temet-work settings` lists one as `project, set by project file`. A value a person sets
with `temet-work set` for the project or one of its milestones wins over the file's: a read
of the file does not overwrite it, and once the person unsets it, the file's value comes back
the next time the file is read. A value the file gave and no longer gives is unset.

A file that does not parse, holds a key it does not know, or names a brief file the
repository does not have at that commit is not applied. The values of the last file that was
applied stay, and `temet-work status` shows a problem naming the project, the commit and the
error. The file refuses some keys by name:

- a key of the machine file, such as `authors` or `[[agent]]`, naming that file;
- `runtime`, `model` and `effort`, which come from the machine file's agents ("Agents",
  below);
- `deploy`, `verify` and `run_in`: commands after a merge belong in a `run` stage in
  `.temet/flow.toml`.

Only a person changes the project file. `temet-work ready` refuses an author's pull request
that adds, edits or removes any file under `.temet-work/`, naming each file. The merge reads
the change again at the head it merges, and sends a pull request that a later commit made
so back to its author with the same reason, merging nothing. The merge names that head to
the code host, so a commit pushed after the read is never merged unread. Without this,
an agent's merged change could set `ci`, `merged_by` or a brief's text, which only a
person sets. The pull request `temet-work add` opens belongs to no issue, so the loop never
merges it; you merge it.

## The machine file

The daemon reads the machine file at start and again each time it is saved. This example
has nearly every key; the setups above show the usual ones:

```toml
# ~/.config/temet-work/config.toml
daemon_host = "hex"  # this machine as other machines reach it over SSH; needed when a checkout is on another machine
listen = "100.64.0.2:7420"  # an address and port the daemon also listens on for clients holding its token; only on a private network such as a tailnet: the traffic is not encrypted
web = "100.64.0.1:8040"  # the address and port the read-only status page is served on, read at start; no page and no open port when left out

[store]
database = "file:/home/vimes/.config/temet-work/database"  # where the database's address is: env:NAME or file:PATH, the variable or the file only you may read that holds postgres://...; the daemon does not start without it

[settings]
permission = "auto"  # what an agent's runtime lets it do without asking: auto, or another mode docs/settings.md lists for each runtime
sync_every = 60  # seconds between reads of a project's issues
effort_cap = "high"  # the highest effort an issue's author is stepped up to when the issue keeps going back to be fixed: high when left out
context_budget = 28000  # estimated tokens available for a stage prompt, 28000 when left out
fresh_at = 200000  # tokens of context at or over which an author is replaced by a fresh one when a review round blocks: 200000 when left out

[settings.reviewer]
remind_after = 20  # minutes an agent its issue waits on may sit idle before it is reminded

[settings.author]
compact_at = 300000  # tokens of context at which an agent's runtime compacts it, from 100000 to 1000000, for a runtime that can be told; the runtime's own when left out
subagent_model = "sonnet"  # the model every subagent of an agent runs, for a runtime that can be told; the agent's own model when left out

[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 3  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself
webhook_channel = "https://smee.io/AbCdEf123"  # the address the repository's webhook deliveries stream from; its issues and pull requests are read on a timer when left out
notify = "env:ROTA_HOOK"  # where the project's notices go: env:NAME or file:PATH, the variable or file that holds the webhook's address; none are sent when left out
case_test = "/home/vimes/bin/case-test"  # the command that runs an eval case's tests, a program there at every commit such as an absolute path; every case is refused for implement when left out

[project.settings]
ci_every = 60  # seconds between reads of a pull request's CI

[[project.checkout]]
machine = "mac"  # another machine the runner knows that has a checkout of the repository
path = "/Users/vimes/src/rota"  # the checkout on that machine
authors = 2  # how many authors work there at once, each in a worktree of that checkout; "main" for one in the checkout itself

[[project]]
id = "rota-api"  # a short name, used in issue ids such as rota#12
repo = "gitlab:ankh-morpork/watch/rota-api"  # the code host and its name for the repository, as host:owner/name
folders_in = "/home/vimes/src"  # a folder the daemon clones the repository into, as folders_in/ID, when it is not there yet; instead of path
authors = "main"  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[area]]
id = "city"  # a short name, shared with the projects', for projects that work together
name = "City Watch"  # its name as shown; the id when left out
projects = ["rota", "rota-api"]  # the projects in it
tracker = "jira"  # the tracker of the area's own issues, when one tracker project serves all its projects
tracker_project = "WATCH"  # the tracker's name for that project

[[milestone]]
of = "city"  # the project or area whose tracker names the milestone
name = "Hogswatch release"  # the milestone, as its tracker names it

[milestone.settings.author]
machine = "mac"  # the machine an agent runs on: any with a checkout for an author, and this one for the others, when left out

[[machine]]
id = "mac"  # a machine: local for this one, or the machine of a [[project.checkout]]
disk_free_min = 50  # gigabytes that must stay free on the disk of its work folders; below it only issues with a worktree there go on; no limit when left out
disk_free_stop = 20  # gigabytes below which nothing starts there but a low_disk command; at most disk_free_min, and 20 or disk_free_min, the smaller, when left out
sessions = 2  # agent sessions at once across all projects
commands = 1  # project commands at once
accept = ["rota", "rota-api"]  # projects accepted here, all when omitted
runtimes = ["claude"]  # the only runtimes it may start, any when omitted

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[agent]]
id = "quick"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "sonnet"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)
escalate_to = "deep"  # the [[agent]] an issue's author steps up to once this one, at its highest effort, sent the issue back again; the ladder ends here when left out

[[group]]
id = "night"  # a short name
name = "Night watch"  # its name as shown; the id when left out
areas = ["city"]  # the areas it takes issues from: each area's own and its projects'
milestones = ["Hogswatch release", "Later"]  # the milestones it works through, first to last; every issue when left out
does = ["refine", "author", "review", "arbitrate", "investigate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
refining_at_once = 2  # how many issues it refines at once
queue_low = 4  # below how many open issues it starts an investigator; 0 for never
investigate_every = 120  # minutes from one investigation's end before the next may start
agent = "quick"  # the [[agent]] each role it runs is started as
agents = { refiner = "deep", arbiter = "deep" }  # an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst
```

### Projects

A `[[project]]` is one repository. `id` names it in issue ids (`rota#12`) and in the rest of
the file. `repo` is the code host, a colon, and the code host's name for the repository:
`github:owner/name`, or `gitlab:` and the full path with every namespace. `path` is your own
checkout of it on this machine, as a whole path. `folders_in`, given instead of `path`, is a
folder the daemon clones the repository into when the checkout is not there yet, at
`folders_in/ID` ("A checkout the daemon clones", below); a project gives one of the two.
`authors` says how authors work in it: a
count of worktrees, or `"main"` for one author in the checkout itself; it is 1 when left out.
"Where authors work", below, has what each does. `webhook_channel` is in "A webhook channel",
below, `notify` in "Notices to a webhook", and `[[project.checkout]]` in "A checkout on another
machine".

A project's `[project.settings]` holds this machine's settings for it, the same keys as
`[settings]`.

### Machines

A `[[machine]]` describes one machine. Give its `id` once, using `local` for the daemon's
machine or the name of a machine with a checkout. The database and `temet-work status` call
`local` by the machine's own name ([More than one daemon on one
database](#more-than-one-daemon-on-one-database)). The daemon reads a checkout under
either its project or its machine. List a project on a machine only once. See
[Session and command slots](#session-and-command-slots) for a complete example.

### Accounts

An `[[account]]` is one sign-in of a runtime, kept in a config folder of its own, so that
agents can start under more than one subscription and an agent whose account is at its usage
limit leaves the next agent free to start under another. Claude Code keeps its sign-in,
settings and sessions in the folder `CLAUDE_CONFIG_DIR` names, and Codex in the folder
`CODEX_HOME` names; these are the two runtimes that take an account. An account of `gemini`,
`opencode`, `agy` or a runtime this build lacks is refused, naming the runtimes that take one.
Antigravity CLI keeps its one sign-in in `~/.gemini/antigravity-cli`, or in the keychain on a
Mac, and every `agy` agent on the machine uses it. A
runtime from an `[[extension]]` takes no account either, so an account of one is refused the
same way.

```toml
# ~/.config/temet-work/config.toml
[[account]]
id = "work"  # a short name the account setting uses
runtime = "claude"  # the runtime it is a sign-in of
folder = "/home/vimes/.claude-work"  # the runtime's config folder for this account, a whole path

[[account]]
id = "home"  # a short name the account setting uses
runtime = "claude"  # the runtime it is a sign-in of
folder = "/home/vimes/.claude-home"  # the runtime's config folder for this account, a whole path

[[account]]
id = "night"  # a short name the account setting uses
runtime = "codex"  # the runtime it is a sign-in of
machine = "local"  # local when left out, or the machine of a [[project.checkout]]
folder = "/home/vimes/.codex-night"  # the runtime's config folder for this account, a whole path

[settings]
account = ["work", "home", "night"]  # the [[account]]s an agent may start under, first to last
```

Claude Code agents start under `work`, the first Claude Code account the list names; Codex
agents start under `night`, the one Codex account the list names. A runtime's own list,
`"account.codex" = ["night"]`, comes before the plain one for that runtime's agents.

`id` is one word, with no comma or space, and an id listed twice is refused. `machine` is
`local` for the daemon's own machine, or the `machine` of a `[[project.checkout]]`. `folder` is
a whole path on that machine. Two accounts with the same folder on one machine are refused,
because one sign-in lives in one folder only. `temet-work check` says when the folder of an
account on this machine does not exist.

The `account` setting lists the accounts an agent may start under, first to last, and is
read per role at every level, like `machine` ("Accounts" in `docs/settings.md`). An agent
starts under the first listed account of its runtime and machine, with the account's folder
in the runtime's variable in place of the daemon's own. While that account is at a usage limit
the start waits; it does not move to the next account listed. When `account` is not set, or
lists no account of the agent's runtime and machine, the agent starts as before, on the
daemon's own sign-in. An agent keeps the account and folder it
started with: removing an account, or giving it a new folder, changes nothing for an agent
already running.

You sign in to each account yourself, once, with its variable set to its folder:
`CLAUDE_CONFIG_DIR=/home/vimes/.claude-work claude`, then `/login`; or
`CODEX_HOME=/home/vimes/.codex-night codex login`. temet-work never signs in. On macOS a
Claude Code sign-in made without `CLAUDE_CONFIG_DIR` is kept apart from the folder, so an
account whose folder is `~/.claude` must be signed in again with
`CLAUDE_CONFIG_DIR=~/.claude` set. A new folder starts without the settings, hooks, plugins,
MCP servers, memory and proxy settings you keep in your usual folder, and temet-work copies
none of them; copy what the agents need into the folder yourself. Every ten minutes the
daemon checks each account's sign-in on its machine, and `temet-work status` lists an account
that is not signed in under Problems, such as `account home (claude on local): not signed
in: ...`. A check that could not be made, as on a machine that cannot be reached, says
`cannot check the sign-in` and why. An account that is not signed in is still taken; its
agent stops at the runtime's sign-in screen and is reminded and replaced like any idle agent.

### Variants

The corpus a session runs under is everything its runtime loads: the instruction files and
settings in its config folder, the project's files in its work folder, and the stage brief
temet-work writes. A `[[variant]]` changes some of it for the sessions that run it and for no
other: each `[[variant.piece]]` adds to, replaces or withholds one file or one passage. The
`variant` setting names the variant a role runs, at every level and per role, as `account`
names accounts ("Variants" in `docs/settings.md`); a value naming a variant the file does not
declare is refused. Plugins and MCP servers are not part of it, and nor are the blocks mike
injects.

```toml
# ~/.config/temet-work/config.toml
[[variant]]
id = "lean"  # a short name the variant setting uses

[[variant.piece]]
in = "config"  # where the piece applies: config (the config folder of the session), work (the work folder) or brief (a passage of the stage brief)
path = "rules/vimes.md"  # a path relative to that folder, or, for the brief, a passage: choices, notes, review, heard, project:ID, rules or end
do = "withhold"  # add, replace or withhold

[[variant.piece]]
in = "work"  # where the piece applies: config (the config folder of the session), work (the work folder) or brief (a passage of the stage brief)
path = "AGENTS.md"  # a path relative to that folder, or, for the brief, a passage: choices, notes, review, heard, project:ID, rules or end
do = "replace"  # add, replace or withhold
text = "Read the issue, change what it names, stop."  # the text an add or replace puts in, inline; give this or from

[settings.author]
variant = "lean"  # the [[variant]] an agent runs: pieces of its instructions added, replaced or withheld for that agent alone
```

A piece of the brief names a passage, and `from` reads its text from a file:

```toml
[[variant.piece]]
in = "brief"
path = "end"
do = "add"
from = "/home/vimes/variants/end.md"
```

An `add` or `replace` takes exactly one of `text` and `from`, a whole path to a file on this
machine whose text is read each time the machine file is read; a `withhold` takes neither. A
variant's text is held to 100 KiB in all. Each path takes one piece; combine
several additions in that piece's text. A file that cannot be read refuses
the variant, so its instructions or settings cannot be silently discarded.

**Config pieces** (`in = "config"`) change the session's config folder. temet-work builds a
folder for that one session, under `variants/` beside the event log: the login folder with
the variant applied. Everything at its top level is a link to the login folder's entry,
except `settings.json` and `.claude.json` (Claude Code) or `config.toml` (Codex), which are
copies, so that a write by the runtime or by the trust step lands in the copy. The person's own
files and the login folder are never changed. An `add` to a file the login folder holds puts
the text after it. The folders a session writes its transcripts in, `projects` and `sessions`,
are always links to the login folder's, which is made empty there when it has none; a config
piece at or under `projects/` or `sessions/` is refused when the file is read, and so is a piece
that names a sign-in file (`.credentials.json`, `auth.json`) or a path with `..`. The folders
are removed 30 days after their last change.

**Credentials** are never copied. Claude Code reads and refreshes its login in the login folder
through `CLAUDE_SECURESTORAGE_CONFIG_DIR`, set in every program of the session, since it
refuses a linked `.credentials.json` and replaces the file on each token refresh. Codex's
`auth.json` is a link to the login folder's, and the variant's `config.toml` sets
`cli_auth_credentials_store = "file"` so that Codex never reads a keyring entry; a login kept in
the keyring is refused, saying so. Every build asks the runtime whether the new folder is
signed in (`claude auth status`, `codex login status`) and a start where it is not fails, with
the reason under Problems.

**The login folder** is the account's folder under an `[[account]]`. Without one it is the
folder the runtime's variable names for the session (`CLAUDE_CONFIG_DIR` from the daemon's
environment), else `~/.claude` for Claude Code; Codex without an account always uses
`~/.codex`. The folder the variant builds from, the one the sign-in is read in and the one the
usage readings are kept for are that one folder. To use another folder, declare an
`[[account]]`.

**Work pieces** (`in = "work"`) never change the work folder: a variant's text reaches no
commit, and the folder's own files stay as they are.

- Claude Code: withholding or replacing a project memory file (`AGENTS.md`, `CLAUDE.md`,
  `CLAUDE.local.md`, `.claude/rules/…`) lists its path in `claudeMdExcludes` in the variant's
  `settings.json`; replacing or adding writes the text as a user rule,
  `rules/temet-variant/<path>.md`. A project skill replaced or added is a skill of the variant
  folder; an added project agent is an agent there. Withholding or replacing a project agent,
  withholding a project skill and any other path are refused, since a project's agents
  outrank the user's.
- Codex: only `AGENTS.md`. Withholding or replacing it sets `project_doc_max_bytes = 0`,
  which turns off every project doc, nested `AGENTS.md` files and project `AGENTS.override.md`
  files too. Replacing or adding writes `AGENTS.override.md` in the variant's `CODEX_HOME`: the
  login folder's global text (its `AGENTS.override.md` when that is not empty, else its
  `AGENTS.md`), then the piece's text. Codex loads only the first of those two files that is
  not empty, so a work piece on `AGENTS.md` together with a config piece on `AGENTS.md` or
  `AGENTS.override.md` is refused, and so is a config piece that adds to or replaces `AGENTS.md`
  where the login folder's `AGENTS.override.md` is not empty. A variant that needs both is two
  variants. Each alone builds.
- A runtime that takes no corpus pieces (Gemini CLI, opencode, Antigravity CLI and extensions) fails the start of
  a session whose variant has a config or work piece, naming the piece.
- The variant's folder is the daemon's `variants/` path, used as it is on the agent's machine,
  as the readers' folders are. Where that path cannot be made, as a `/home/…` path on a Mac, the
  start fails with that reason under Problems. A variant of brief pieces only builds no folder
  and runs anywhere.

**Brief pieces** (`in = "brief"`) change a passage of the stage brief. The passages are
`choices` (how to record a choice), `notes` (how to record notes), `review` (how a reviewer or
arbiter reads the change), `heard` (the notes heard on the issue), `project:ID` (that project's
own text from its `[briefs]`), `rules` (the kept rules) and `end`, a paragraph added before the
STOP paragraph. `{issue}` in added or replaced text stands for the issue's id. The parts the
loop's own steps depend on are not passages and a piece naming one is refused: the line that
names the issue and its pull requests, the lists of checks, points and fixes, the commands an
agent reports its step with, and STOP.

A session records what it ran under: the variant's id and, for each piece, where, what and
the SHA-256 of its text, never the text. A resume carries on only under the same variant by id
and by every digest; one that changed starts fresh. `temet-work check` names each variant.

### Settings

`[settings]` holds the settings of how this daemon runs agents, for every project: `runner`,
`permission`, `machine`, `account`, `variant`, `remind_after`, `reminders`, `starts`, `sync_every`, `ci_every`,
`effort_cap`, `compact_at`, `subagent_model`, [`sandbox` and `sandbox_hosts`](settings.md#claude-code-sandbox),
`fresh_at`, `trial_issues`, `analyse_every`,
`analyst_budget`, `eval_main_score` and `eval_cost_ratio`.
A table named for a role, such as `[settings.reviewer]`, holds that role's values.
`[project.settings]`, an area's `[area.settings]` and a `[[milestone]]`'s
`[milestone.settings]` hold the same keys for that project, area or milestone. `docs/settings.md`
has each setting, the levels it is read at and what it does.

A setting whose home is the project file, such as `ci` or `merged_by`, is refused here,
naming the project file and its key there. So are `runtime`, `model` and `effort`, which an
`[[agent]]` gives.

A `[[milestone]]` names its project or area with `of`, and its name as the tracker names it.
In Jira, that is a fix version.

### Areas

An `[[area]]` is a set of projects that work together, such as an interface and the service
behind it: `docs/areas.md` says why it exists and how an issue across several repositories
is worked. When one tracker project holds the issues of all its repositories, the area names
it with `tracker` and `tracker_project`, both or neither, and its projects' own trackers are
not read. An area shares its ids with the projects, and a project is in one area at most.

### Agents

An `[[agent]]` is what a role is started as: a runtime, a model and an effort. A group names
one for all the roles it runs with `agent`, and one for a single role with `agents`, which
wins over `agent`. The machine file is refused when a role a group does has no agent, when a
group names an agent that is not listed, or when `agents` names a role the group does not do.

| `runtime` | Program | `model` | `effort` |
|---|---|---|---|
| `claude` | Claude Code | `opus`, `sonnet`, `haiku` and the other names Claude Code takes, or `claude-*` | `low`, `medium`, `high`, `xhigh` or `max`, passed as `--effort` |
| `codex` | Codex CLI | `gpt-*`, such as `gpt-5-codex`, or `o1*`, `o3*`, `o4*`, `codex-*` | `minimal`, `low`, `medium`, `high` or `xhigh`, passed as `-c model_reasoning_effort=E` |
| `gemini` | Gemini CLI | `gemini-*`, such as `gemini-2.5-pro`, or `auto`, `pro`, `flash`, `flash-lite` | none: Gemini CLI has no effort option |
| `opencode` | opencode | `provider/model`; OpenRouter's models are `openrouter/...` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`, as the model's variant `provider/model#E`; which of them a model has depends on its provider |
| `agy` | Antigravity CLI | `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-carbon`, `claude-opus-5-5` or `claude-sonnet-5-5` | `low`, `medium`, `high` or `xhigh`, passed as `--effort`; a model without `xhigh` runs at `high` |

`docs/settings.md`, "What each runtime takes", has the full lists, the program each runtime
starts and how each `permission` value reaches it.

An effort the runtime does not take is refused, naming the ones it takes. An agent with no
effort, on a runtime that takes one, is refused too, and an effort on `gemini` is refused,
naming the runtimes that take one. `temet-work check` prints each agent with the program and
arguments it would start.

The runtime, model and effort of an agent come only from the agents in the machine file,
and for one issue from a person or a plan. `temet-work set rota#12 model opus` gives one
issue another model, recorded for the runtime its author runs, and a refiner's plan may name
a model or an effort for the issue's author. A value at a project, area, milestone or global level is
not read, and `temet-work set` refuses one there (`docs/settings.md`, "Runtime, model and
effort").

`escalate_to` names the agent an issue's author steps up to when the issue keeps going back
to be fixed and the effort has reached `effort_cap`; that agent may name its own. In the
example above, an author on `quick` steps from `medium` to `high`, then becomes `deep`. The
machine file is refused when `escalate_to` names an agent that is not listed, or when a
ladder comes back to an agent already on it. A `permission` is held to the runtime of every
agent on a role's ladder, not only the first. With no `escalate_to`, the ladder ends at the
cap. `docs/settings.md`, "Escalation", has every step and what stops one.

An author that keeps one session across every review round re-reads all of them on each
request. Three settings keep its context small. Under `[settings.author]`,
`compact_at = 300000` has Claude Code compact an author's context at 300,000 tokens, and
`subagent_model = "sonnet"` runs every one of its subagents on `sonnet`; both reach Claude
Code as environment variables, and the other runtimes leave them out. `fresh_at` (200,000
tokens unless set) decides what happens when a review round blocks: an author whose latest
reading holds at least that much context is stopped, and a fresh author starts with the
issue, the plan, the pull requests and the review's points in its brief, instead of having
the round typed into its long session. `docs/settings.md`, "Keeping an author's context
small", has the details.

### Routes

A `[[route]]` says which `[[agent]]`s may run some of the work. Without routes an agent
runs what the project's stage file names, else its group's agent, as above. In a machine
file that lists the project `watch`, with a checkout on `quirm`:

```toml
[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "second"
runtime = "codex"
model = "gpt-5-codex"
effort = "high"

[[machine]]
id = "quirm"
runtimes = ["codex"]  # the only runtimes it may start, any when omitted

[[route]]
id = "reviews"  # a short name
roles = ["reviewer"]  # the roles it is for, from refiner, author, reviewer, arbiter, investigator and analyst, every one of them when left out, or schedule and summary
use = ["deep", "second"]  # the [[agent]]s it allows, first to last: the first whose runtime the machine may start is used

[[route]]
id = "watch-security"
priority = 10  # of the routes that match a start, the highest is followed; 0 when left out
projects = ["watch"]  # the projects it is for; every project when this and areas are left out
reviewers = ["security"]  # the reviewers it is for, by their names in the stage; every one when left out
machines = ["local"]  # the machines it is for, local for this one; every one when left out
use = ["second"]
```

Here reviewers run `deep` on this machine. On `quirm`, which may start only `codex`, they
run `second`. The `security` reviewer of `watch` runs `second` on this machine.

A route for scheduled sessions or issue summaries says so in `roles`, and lists one agent:

```toml
[[route]]
id = "nights"
roles = ["schedule"]
projects = ["watch"]
use = ["second"]

[[route]]
id = "notes"
roles = ["summary"]
use = ["small"]
```

A route with no `roles` is for the six agent roles and leaves both alone.

- A session of the project's `.temet/flow.toml` runs the route's agent. The schedule's own
  `program`, `model` and `effort` are passed over, so a change to the repository cannot
  choose another provider. `temet-work schedule watch test bell` shows both.
- A schedule in your machine file keeps the `program` it names. One that names none runs
  the route's agent, with its own `model` and `effort` where it gives them. A model that
  runtime does not take keeps the run waiting, with the reason.
- A run placed before its route changed does not start. It ends with the reason, and the
  next run follows the new route.
- A summary follows the route of the issue's project in the file of the daemon that writes
  it, unless `summary_model` is set. Summaries take no effort. A file that gives them to a
  runtime that writes none is refused. When `summary_model` names such a runtime, or one
  this machine may not start, Problems gives the reason, `temet-work settings ISSUE` shows
  the same one under Starts, and `temet-work check` shows it under Summaries. None of the
  three checks a sign-in: a call that fails for that is reported when it is made.

`id` and `use` are required. The conditions are `roles`, `projects`, `areas`, `stages`,
`reviewers` and `machines`, and a route matches a start that meets all it names. An
investigator or analyst has no stage and counts as work of its group's first project.

- The route with the highest `priority` is followed. Two routes of one priority that can
  match the same start are refused, naming both.
- The runtime, model and effort all come from one agent of the route. Nothing is taken from
  the project's stage file or the group. `docs/settings.md`, "Runtime, model and effort",
  has the order with the values set for an issue.
- `use` is the whole list of what may run. When the machine may start none of its agents,
  the start waits and Problems says why. A usage limit or an outage moves nothing to the
  next agent: the start waits as it does without routes.
- The machine is the one the agent runs on: its work folder's for an author, and where its
  `machine` setting puts any other agent.
- The routes followed are those in the file of the daemon that looks after that machine.
  Routes of two files are never joined, so two machines can route one group's work
  differently, and can bind one agent id to different runtimes.

`runtimes` in a `[[machine]]` holds every agent there, with or without a route, whatever
names the runtime. `temet-work machine set quirm runtimes codex` changes it. It holds scheduled sessions and issue summaries too. The daemon
does not ask for the program of a runtime this machine may not start, so two machines can
keep the same `[[agent]]` entries.

A save applies to the next start. A running agent keeps what it started with. An issue
whose last agent ran a runtime its route no longer lists starts a fresh session, and
`temet-work resume-agent` refuses the old one.

The file is refused when a route names something the file does not list, an empty or
repeated list, or an agent that none of its machines may start. `temet-work agent remove`
refuses an agent a route names. For a file refused for its routes, `temet-work check`
names the routes and what to change, and leaves out any other word of the file. The daemon's
Problems, after a save, has the word too. `temet-work project remove` refuses a project that
is a route's only one.

`temet-work check` starts nothing and prints each route, the program it starts on each
machine, and each agent or route that is never used. `temet-work settings watch#12` lists,
under Starts, what every session, reviewer and arbiter of the issue would run now, on which
machine, where each value is from and what was passed over. A `stages` or `reviewers` name
that no stage file has, such as a misspelt one, matches nothing. It is not refused, since a
project can add the stage later: `check` says the names are not checked, and Starts says
`no route matches it` on each start that all the routes miss.

## Schedules

A project lists its schedules in `.temet/flow.toml`. For example, the Watch
can check its rota once between 22:00 and 02:00, then check the report when
that run finishes.

```toml
# .temet/flow.toml
[schedules]
zone = "Africa/Johannesburg"

[[schedule]]
name = "night-watch"
every = "day"
at = "22:00-02:00"
run = "scripts/check-rota"
machines = ["tower", "yard"]
checkout = "worktree"
timeout = "15m"
report_on = "issue:12"
keep = 14

[[schedule]]
name = "report"
after = "night-watch"
run = "scripts/check-report"
```

To keep your own schedule, add it to the daemon's machine file with the
project's id. If the project and machine are already listed, add the
`[[schedule]]` entries and set `disk_free_min` on the existing machine.

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine

[[machine]]
id = "local"  # a machine: local for this one, or the machine of a [[project.checkout]]
disk_free_min = 20  # gigabytes that must stay free on the disk of its work folders; below it only issues with a worktree there go on; no limit when left out

[[schedule]]
project = "rota"  # the id of the project for this personal schedule
name = "morning"  # a name unique among this project's schedules
every = "weekday"  # how often to run, such as day or 30m
at = "06:30"  # a local time or a window that ends before the closing minute
zone = "Africa/Johannesburg"  # a time zone name such as Africa/Johannesburg
jitter = "2m"  # the most time to add to a scheduled start
run = "scripts/check-patrol"  # a command for this run
report_on = "issue:12"  # the issue or pull request that gets the report
keep = 14  # how many ended runs keep their logs and reports

[[schedule]]
project = "rota"  # the id of the project for this personal schedule
name = "space"  # a name unique among this project's schedules
on = "low_disk"  # the change that starts this schedule
filters = { machine = "local" }  # patterns for the change fields
brief = "Check space on {event.machine}."  # instructions for a session
```

Use letters from A to Z, digits, underscores or hyphens for a name. If the
same name appears in both files for one project, the daemon reports both
sources and waits for you to rename one. A bad entry in the flow file leaves
the project's stages intact. A rejected machine file leaves the previous
configuration in effect. Schedules are enabled by default. Set `enabled = false`
on one entry to disable it or under `[schedules]` to disable all entries in
that file. Enabling a schedule starts it from that moment, including any
window already open.

To stop one without editing a file, use `temet-work schedule PROJECT off NAME`, and `on` to
start it again. The daemon keeps that setting beside the definition, through a restart and an
edit of the entry. [The schedule commands](commands.md#schedules-of-a-project) also list,
test, run and report on schedules.

### When a run is due

Choose one timing for each entry.

- Use `every = "day"`, `"weekday"`, `"week"` (Monday) or a list such as
  `"mon,wed,fri"` with an `at` time. A window includes its opening minute
  and ends when the clock reaches its closing time. It can cross midnight.
- Use `every = "hour"` or an interval from `"5m"` through `"24h"`. An optional
  `at` window limits which starts count. Intervals start at local midnight
  each day.
- Use `cron = "30 6 * * mon-fri"` for 06:30 on weekdays. Give five fields
  in order for minute, hour, day of the month, month and weekday.
- Use `after` for a run following another schedule in the same file and
  project. Both success and failure release the next schedule, even when
  the failed run will retry. A missing name or a cycle is a configuration problem.

Times use the entry's `zone`, then the file's `[schedules]` zone, then UTC.
A time skipped by a clock change moves forward by the gap. A repeated time
runs once, at its first occurrence. For a timed run, `jitter` adds a repeatable
delay up to the given duration, within the window. Without it there is no delay.

On a shared database the daemon holding the global claim publishes the personal
entries of every machine's file. Only the daemon holding the project's claim
decides a run, and the run goes on a machine that daemon looks after. A hold or a paused claim suspends decisions. After downtime,
an open window or a point less than five minutes past runs immediately.
Closed windows and points at least five minutes old make one missed record
per schedule with the first and last times and the count. The daemon keeps
the next occurrence, waiting run, active run ids and recent starts across a
restart or a change of claimant.

### Starting a schedule on a change

Use `on` in place of a time or `after`. To check the lamps when someone
closes an issue in a Night Watch milestone, add this entry to the flow.

```toml
# .temet/flow.toml
[[schedule]]
name = "lamps"
on = "closed"
milestone = "Night Watch 1*"
number = 're:^(?P<ticket>[0-9]+)$'
debounce = "30s"
skill = "lamps"
brief = "Check issue {event.number} in {repo} on {date}. Read {changes} for ticket {match.ticket}."
program = "codex"
effort = "high"
checkout = "readers"
timeout = "45m"
report_on = "event"
```

Each change carries `id`, `kind`, `project`, `source` and `at_ms`. A schedule
can also use the fields of its kind.

| Change | Fields |
| --- | --- |
| `opened`, `closed`, `reopened` | `number`, optional `milestone` title |
| `labelled` | `number`, `label`, optional `milestone` title |
| `pull_opened`, `pull_closed` | `number` |
| `merged` | `number`, `branch` it merged from when the code host names it |
| `push` | `branch`, `before`, `after`, `commits`, `complete` |
| `check_failed`, `check_passed` | `branch`, `head`, `name`, `run` |
| `low_disk` | `machine`, `free_bytes`, `disk_free_min` in decimal GB |

Write a field directly or put it in `filters`. Use `filters` for a field
whose name already has a job, such as `filters = { name = "tests", run = "23" }`
for a check or `filters = { after = "ab*" }` for a push. A workflow or issue
action keeps its own `milestone`, so filter on it with
`filters = { milestone = "Night Watch 1*" }`. An entry with an `issue` table can use
`milestone` as a filter, because the table holds the new issue's own. On `low_disk`,
`machine` filters the reading.

All fields you specify must match. A glob covers the whole value. Use `?`
for one character, `*` for any number within a path component and `**` to
cross slashes. Use `[1-3]` for a range, `{yard,tower}` for alternatives and
a backslash to quote a character. Prefix a regular expression with `re:`.
Single quotes in TOML keep backslashes intact.

A list such as `branch = ["release/**", "main", "!release/old/**"]` accepts
any positive match unless an exclusion matches. An exclusion alone accepts
everything else. A missing field cannot satisfy a positive filter. A list
field such as `commits` is checked one item at a time. The first matching
positive pattern supplies the named captures, in field name, item and pattern
order. Each field takes up to 64 patterns of up to 4096 bytes each.

A trigger starts at its place in the project's log. An earlier change cannot
start it, even in the same millisecond. Changing filters or enabling it again
starts a new boundary. Editing the action keeps the boundary. A burst keeps
each distinct change id and restarts the debounce period at the last match.
The request and its retries carry the last change's fields as `{event.FIELD}`
and that change's named groups as `{match.NAME}`.

The project's daemon watches its own machine and the machines with a current
work folder for that project. A fresh reading strictly below `disk_free_min`
raises one change, even on the first reading. It takes a fresh reading at or
above the limit to arm the next crossing. A missing or stale reading does
neither. Adding a schedule while the disk is already low waits for the next
crossing.

### Where a schedule runs

The daemon tries the listed `machines` in order, then the other known
machines in name order. Each must accept the project and have room in
the command or session pool. A machine below a disk limit can still
run a cleanup command triggered by `low_disk`. Sessions need a signed-in
runtime. Use `account` to select a configured account and `plugins` to
list required plugins. The runner must reach the machine. Remote sessions
also need `daemon_host` so they can send their result home. When all
machines are busy or ineligible, Problems lists the reasons.

A missing checkout is cloned on the selected machine. If the project
has no checkout there, the runner keeps a managed clone in
`$XDG_STATE_HOME/temet-work/checkouts` on that machine. The state directory
defaults to `$HOME/.local/state`. The project's `setup` runs on a new clone
and when preparing a fresh worktree. A session waits for a command slot
when setup is needed and releases it once preparation finishes.
Choose `checkout` according to what the work needs.

| Value | Working folder |
| --- | --- |
| `worktree` (default) | A separate detached worktree at the fetched default branch head. The daemon removes it after the run. |
| `folder` | The project checkout as it stands, including local edits. The command or session can change those files. |
| `readers` | The readers' worktree. A reader joining another uses the files already there. Keep this work read-only. |

The command runs through the shell at low CPU priority and idle I/O
priority where available. Both kinds of work have an hour by default.
Set `timeout` to change it. Each machine needs `temet-work` on its path.
The run keeps the tail of combined output (up to 1,000,000 bytes), exit
status, timeout and truncation flags, CPU milliseconds and peak bytes
when reported.

Both kinds receive the run id in `TEMET_WORK_RUN`, the schedule name in
`TEMET_WORK_SCHEDULE`, the project id in `TEMET_WORK_PROJECT`, the repository
name in `TEMET_WORK_REPO` and the working directory in `TEMET_WORK_FOLDER`.
`TEMET_WORK_SINCE` holds the previous completed checkout commit. It is
empty on the first run and on the first run after re-enabling a schedule.
`TEMET_WORK_CHANGES` names a file on that machine with one JSON change per
line up to admission. The first run covers at most a day since activation.
Later runs start after the previous run's last change. The file marks
gaps, including when the list reaches its 1,000,000-byte limit. A retry
keeps its original history window. For a matched close,
use `"$TEMET_WORK_EVENT_NUMBER"` and `"$TEMET_WORK_MATCH_TICKET"` in a
command. Values are data. Quote them when passing them to other programs.

The example starts a session with `/lamps` and the filled brief. Install
that skill on the chosen machine or omit `skill` to send the brief alone.
The session has no issue role. Where a [route](#routes) for schedules matches the project,
it gives the runtime, model and effort. Otherwise select its runtime with `program` and set
`model`, `effort` or an `agent` file name where the runtime supports it.
For OpenCode, specify a model when setting effort.
The daemon fills the repository name and the date in the schedule's zone.
Missing event fields and captures expand to empty text. Inserted values
are expanded once. The brief includes up to 16 KiB of the change file.

The session finishes with [a run note](commands.md#scheduled-session-results).
An idle session gets two reminders ten minutes apart by default. A third
idle interval ends it. Set `remind_after` and `reminders` to change this.
A usage limit suspends idle reminders. A refused reminder can be retried
twice and only a delivered reminder counts. After a failed start, other
runs using the same runner and machine wait too. The wait starts at one
minute and doubles up to thirty minutes. A started session holds its
place until the terminal stops. After a claim changes hands, a daemon
needs access to the original terminal server to finish the run.

### Opening an issue

An `issue` table opens an issue in the project's tracker. The daemon sends it
itself, so the run needs no machine, session or command. The project needs a
tracker of its own, as one whose issues come only from its area's tracker has
nowhere to open it.

```toml
# .temet/flow.toml
[[schedule]]
name = "relief"
on = "closed"
milestone = 're:^Night Watch (?P<watch>[0-9]+)$'

[schedule.issue]
title = "Relieve watch {match.watch}"
body = """
Issue {event.number} closed on {date}.

{changes}"""
labels = ["rota", "watch-{match.watch}"]
milestone = "Night Watch {match.watch}"
```

| Key | What it takes |
| --- | --- |
| `title` | Text, required |
| `body` | Text. `{changes}` is the project's changes since the last issue the schedule opened, one JSON object on each line, up to 16 KiB. |
| `labels` | A list of label names |
| `milestone` | One open milestone, by its number or its exact title |

Each field can hold `{date}`, `{repo}`, `{match.NAME}` and `{event.FIELD}`. Only
the body can hold `{changes}`. A name in braces that no run of the schedule could
fill is an error in the file, listed under Problems. Braces around anything
other than one word stay as written. A field the change leaves out fills with
empty text, and an empty label or milestone is left off. A run whose title comes
out empty, or whose milestone is not open, fails and opens nothing.

A schedule has one issue open at a time. While the last issue it opened is
open in the tracker, a run is skipped and its report names that issue:
`watch#12, the last issue it opened, is still open`. The daemon asks the
tracker before each new issue, so an issue that was closed and opened again
still counts as open. A skipped run counts as a success for an `after`
schedule and does not use up `at_most`. The daemon remembers the last issue
when the entry is edited, turned off or renamed back, and when its runs are no
longer kept. Two schedules with different names each have an issue of their own.

The labels and the milestone go with the issue in one request. When the
tracker opens the issue without some of them, as GitHub does for a token that
may not set them, the run passes and its report names what is missing. A
GitLab label with a comma and a Jira label with a space are refused, and so are
labels or a milestone for a tracker extension that speaks a version before
tracker 1.13.

When the tracker's answer is lost, the issue may or may not exist. That run
fails, and the next one looks for it by the marker line in its text, first
among the recent issues and then among the open ones. If it is there, the
schedule treats it as its last issue. If not, the daemon opens another once ten
minutes have passed since the lost request, because a tracker's list can lag
behind. With `retries` set, the failed run tries again by itself.

### Running or pausing milestones

A `milestone` table runs or pauses the open milestones it names, as
`temet-work milestone run` and `temet-work milestone pause` do. To let the second
Night Watch milestone plan its issues once the first has no open issue left, add
this entry.

```toml
# .temet/flow.toml
[[schedule]]
name = "next-watch"
every = "hour"

[schedule.milestone]
run = "Night Watch 2*"
until = "plan-review"
when_empty = "Night Watch 1*"
```

| Key | What it takes |
| --- | --- |
| `run` or `pause` | The milestones to run or to pause. Set one of the two. |
| `until` | With `run`, the last stage to start: a stage of the project's flow or of an issue in the milestone, or a word that `temet-work milestone run --until` takes. Without it the milestone runs to the end. |
| `when_empty` | The milestones that must have no open issue first |

Name a milestone by its number, as `7` or `"#7"`, or by a pattern for its title.
A pattern is a glob or, after `re:`, a regular expression, as in
[a change's filters](#starting-a-schedule-on-a-change), without exclusions. The
number is the milestone's number on GitHub, the id GitLab's API gives it, and
the version id in Jira. Only milestones that are open in the tracker count.

Every milestone that `run` or `pause` matches changes in one step. When one of
them cannot take the stage in `until`, or none matches, the run fails and none
changes. A milestone that already runs to that stage, or is already paused or
stopped, is left as it is. A pause lets running sessions finish, as the command
does. Times set with `--at` and settings of single issues stay.

With `when_empty`, the run waits until the tracker shows each matching milestone
open with no open issues. The daemon counts them when it has read the whole
list after the run was due, from the project's own tracker. It asks for one such read, which all waiting
schedules of the project share, and afterwards judges again at each ordinary
sync (`sync_every`). Meanwhile Problems and `temet-work schedule PROJECT` say
what the run waits for, such as `Night Watch 1 has 2 open issues`. A new
arrival joins the waiting run. Keep the first milestone open until the second
has started: once no open milestone matches, the run goes on waiting and says
so.

### Where a run reports

Each finished run keeps a report. A session's report is the text of its run
note, word for word. For a command, and for a session that ended without a
note, the daemon writes the outcome, the reason for a failure and the exit
status, processor time and memory when the run measured them. For an `issue` or
`milestone` table it writes what the run did or why it was skipped.

`report_on` also puts the report in a comment.

| Value | Where the comment goes |
| --- | --- |
| `"event"` | The issue or pull request of the change that started the run. With `debounce` it is the last matching change. A change about neither, such as a `push`, gets no comment. |
| `"issue:12"` | That issue of the project's tracker, under the key the tracker uses, such as `"issue:WATCH-12"`. |

Without `report_on` the report stays with the daemon. `report_to` is another
name for the same setting.

The first run writes the comment and later runs of the same schedule edit it,
so an issue or pull request has one comment for each schedule that reports on
it. When runs overlap, the comment holds the report of the one that started
last. A comment is at most 16 KiB and says where the daemon keeps the whole
report. GitHub, GitLab and Jira take these comments, as does a tracker
extension that speaks tracker 1.12 or later. The comment carries two marker
lines by which the daemon finds it again. GitHub and GitLab hide them, and
Jira shows them as text.

A comment that could not be written is listed under Problems with the reason
and leaves the run's own outcome as it was. The daemon tries again with the
schedule's next run. When an answer was lost on the way, it first waits three
minutes and looks for the comment.

### When a run fails or is missed

Each run that fails, cannot start or is missed raises one
[notice](commands.md#notices) with an id of its own. Runs missed during one
stretch of downtime share a notice, which gives their count and the first and
last times. At most `keep` notices of a schedule stay at once, the newest ones.
A failure's notice gives the first line of the reason, and the
project's `notify` address gets the same text. The notice ends when a later run
of the schedule passes, when the run is no longer kept or when the schedule is
turned off, removed or changed. A skipped run raises no notice and ends earlier
ones, as a run that passes does.

### What a run made

Every run gets a marker line of its own, in the brief of a session and in
`TEMET_WORK_RUN_MARKER` for both kinds. Put it on a line by itself in the text
of each issue and pull request the run opens:

```sh
printf 'The bell rope is worn.\n\n%s\n' "$TEMET_WORK_RUN_MARKER" > body.md
gh issue create --title "Replace the bell rope" --body-file body.md
```

When the run ends, the daemon looks for its marker in the issues and pull
requests opened since the run started, closed ones included, and names those
it finds in the comment. Before the next run of the schedule it looks for the
markers of the runs that ended in the last 24 hours. A session reads what they
made in its brief, and a command in `TEMET_WORK_MADE`. Titles, branches and
authors are not compared.

Each look reads at most four pages of 100 from the tracker and four from the
code host. When there were more, or a read failed, the report says that the
list may be incomplete and Problems gives the reason.

### How many runs are kept

`keep` is the number of finished runs a schedule keeps, 50 by default. Once
another run finishes, the oldest goes with its log and its report. Lowering
`keep` removes the extra runs at once. Runs that are still going, or whose
comment is still to be written, stay. The comments themselves stay where they
are, and a later run still edits them.

### What a scheduled session may change

A scheduled session reads what `temet-work` shows and sends its own result.
To let it change something, name the change in the schedule's `allow` list.
This entry lets the session label a new issue and put it in a milestone.

```toml
[[schedule]]
name = "triage"
on = "opened"
skill = "temet-work:triage"
allow = ["labels", "milestone"]
```

| Word | What the session may send |
| --- | --- |
| `labels` | `temet-work label` for the issue whose opening or reopening started the run |
| `milestone` | `temet-work assign-milestone` for that issue |
| `file` | `temet-work file` for the project, with no `--depends-on` or `--part-of` |
| `tidy` | `temet-work tidy PROJECT`, with or without `--dry-run` |

The list goes with a `skill` or `brief`. The daemon reads it from the schedule
that started the run, so neither the skill's name nor anything the session
reads adds to it. The permission ends with the run. A label or milestone
write must carry the version the session read and cannot use force. Of
repositories, the session can read only its project's own through `tracker`.

Where several daemons share a database, labels, milestones and filings go
through the one holding the global claim. A session run by another daemon is
told so and changes nothing.

### What waits in the queue

Each schedule has room for one waiting run. New arrivals join it.
`debounce = "30s"` waits for 30 quiet seconds. By default there is no
debounce or start limit. While a run is active, `overlap = "queue"` (the
default) waits, `"skip"` drops the arrival and `"allow"` permits another
start. `at_most = "3/h"` or `"5/day"` limits starts over a rolling hour or
day. The earliest due run goes first. Ties go to higher `priority` (1 to 9,
default 5), then earlier arrivals, then project and schedule name. A failed
run gets up to `retries` further attempts (0 to 10, default 0) after 30
minutes, one hour, two hours and then four hours each.

A run request names one kind of work. Use `run` for a command, `skill`
or `brief` for a session, an `issue` table to open an issue or a `milestone`
table to run or pause milestones. An entry from TemeT with `issue = "FILE"`, or
with `workflow` and a `milestone`, is still read. No part of the daemon does
that work, so its runs are listed under Problems as not started.

### Schedules temet-work ships

`temet-work schedule PROJECT gallery` lists six schedules. `copy NAME` prints one for the
project's flow file, where everyone who works on the project shares it. `add NAME` puts it
in your own machine file instead.

| Name | When | What its skill does |
| --- | --- | --- |
| `morning-cleanup` | weekdays, 05:00 to 07:00 | Runs `temet-work tidy` to remove what finished issues left behind. |
| `morning-report` | weekdays, 07:00 to 09:00 | Reports what merged, what failed and what waits on you. |
| `docs-check` | Mondays, 06:00 to 09:00 | Opens one issue for documents that name what the code no longer has. |
| `triage` | an issue opens | Gives the new issue its labels and milestone. |
| `release-notes` | a `release/` branch merges | Drafts the release named after the branch. |
| `disk-sweep` | a disk falls below its `disk_free_min` | Removes build output nobody changed for a week. |

Each one starts a session with a skill of the `temet-work@temet-ai` plugin, such as
`/temet-work:triage`. Adding or copying an entry needs no plugin. A run waits until a machine
has it, and Problems says so. No schedule's session starts on a machine below its
`disk_free_min`, so `disk-sweep` waits until there is room again. The entries name no
model, so the project's settings choose it. Times are in UTC until you set a `zone`.

This is the `triage` entry as `copy` prints it.

```toml
# .temet/flow.toml
# Gives a new issue its labels and milestone as it opens.
[[schedule]]
name = "triage"
on = "opened"
skill = "temet-work:triage"
plugins = ["temet-work@temet-ai"]
allow = ["labels", "milestone"]
brief = "Triage issue {event.number} of {repo}."
```

## Where authors work

Each issue's author works in a folder of its own: a worktree, or the project's main folder.
A refiner, reviewer, arbiter or investigator never works in one. On a machine where the
configuration gives the project a checkout (`path`, `folders_in` or a `[[project.checkout]]`),
it runs in `readers` in the checkout's worktrees folder (`.claude/worktrees/readers`, or under
the `worktrees` the project's stage file sets), a detached git worktree of the checkout,
shared by all the project's readers there. Before each reader starts, the daemon makes it when
it is missing, fetches, and puts it at the head of the default branch with nothing
uncommitted. It runs no `setup` there,
and the readers build nothing in it. A plain folder already at that path, as one from before
readers shared a checkout, is removed first, but only when no other reader runs there. While
another reader runs there the refresh removes nothing and makes the folder only when nothing
is there, and if it fails the new reader starts in the folder as it stands. With no other
reader there, a refresh that fails starts no reader there for a growing delay, a minute at
first, and holds back no other start on the machine. The folder the daemon once kept for the
project, `readers/PROJECT` beside the event log, is removed by the first such reader to start
with no other reader running; a failed removal is listed under Problems and does not stop it.
On a machine with no checkout of the project the folder is empty, `readers/PROJECT` beside the
event log: the daemon makes it before such an agent starts and never empties it.

Before each agent starts in a folder, the `claude` runtime marks the folder trusted
(`hasTrustDialogAccepted`) in Claude Code's own user file, `.claude.json` in the folder
`CLAUDE_CONFIG_DIR` names, else in your home folder. It changes only that folder's entry
and leaves a folder already trusted alone. For a folder on another machine this happens on
that machine, in its user file ("A checkout on another machine", below). The `codex` runtime
does the same in Codex's `config.toml`, in the folder `CODEX_HOME` names, else `~/.codex`,
with `[projects."ROOT"] trust_level = "trusted"`, where ROOT is the main checkout of the git
repository the folder is in (the entry Codex itself writes when you answer its trust
question), or the folder itself outside git. An agent stopped at
a prompt the daemon cannot answer is listed under Problems with its name, its folder and the
prompt, and the line goes when the agent goes on or ends. An agent whose turn ended in an
error, such as a usage limit, is listed the same way with the line its turn ended on
(`docs/architecture.md`, "Who coordinates"). An agent stopped on a usage limit is sent
`continue` after a wait, and no other agent starts on its account until a turn goes through
(`docs/commands.md`, "An agent at its usage limit").

Before the daemon types a message into a Claude Code or Codex agent, it reads the agent's
screen. While the input box holds text that was not sent, such as a prompt an interrupt put
back or a person's draft, or a dialog is open in its place, the daemon types nothing and tries
again 30 s later. After three tries in a row the agent is listed under Problems, as
`author-12: input box holds unsent text` or `author-12: an update dialog is open`, until the
message goes. The daemon never clears the box: send or delete the text yourself. When a send
starts no turn and the text is still in the box, the daemon presses Enter up to two more times;
if the text is still there, it lists `author-12: the message stays unsent in its input box after
2 more Enter presses` and does not type the message again. A screen the check does not
recognise is typed into as before, and so is an agent of another runtime.

### Worktrees

An issue's worktree goes under `PATH/.claude/worktrees/issue-N` by default. The
`[project]` table in `.temet/flow.toml` can set `worktrees` and `branch`. For example,
`worktrees = "wt"` and `branch = "fix-{n}"` give issue 6 the folder `PATH/wt/fix-6`.
That folder stays the same even when the issue uses a branch such as `vimes/fix-lamps`.

For a new worktree, temet-work first looks for an open pull request for the issue
with its head in the same repository. On GitHub it reads the pull requests that
would close the issue and the branches linked under **Development**. It uses the
first matching pull request's branch, then the first linked branch if there is
no match. It skips forks. Otherwise it uses the configured issue branch
(`issue-N` by default).

If another folder of the checkout has that branch checked out, the author waits.
The issue's `waits` list shows `branch issue-12 is checked out in FOLDER`. Switch
that folder to another branch to let the author start. Preparation checks again
after a minute, or as soon as temet-work removes or switches back the holding
folder. There is no separate poll.

The worktree shares the checkout's `.git`; temet-work adds its folder to the checkout's
`.git/info/exclude`, so the checkout's `git status` does not show it. `authors = 3` says how
many authors run at once on the machine: the machine file's folders `worktrees/rota/1`..`3`
beside the event log (`~/.local/state/temet-work/worktrees/rota/1` with the default log) are
the slots that count them. The next preparation removes an old pool worktree there
if it is clean. A dirty one stays in place while preparation of the issue's own
worktree continues. temet-work makes, sets up and removes the
worktrees through herdr-core on the checkout's machine, never on the daemon's loop.

Before an issue's author starts, temet-work makes the worktree ready:

1. For a new worktree it fetches from `origin`. If another Git process holds a ref lock,
   it retries after one, two and four seconds before reporting a failure.
2. It starts at the remote branch when available. If only a local branch exists, it keeps
   its commits. Otherwise it creates the branch from the remote default branch. An existing
   worktree keeps its commits and uncommitted files.
3. It copies in your checkout's instruction files that git ignores in the worktree, through
   a committed `.gitignore` or `.git/info/exclude`, and that neither folder tracks:
   `CLAUDE.md`, `CLAUDE.local.md` and `AGENTS.md` at the top, and the files under
   `.claude/rules`, `.claude/agents`, `.claude/skills` and `.claude/commands`. A file that
   is only untracked in your checkout is work in progress and is not copied, and neither is
   one an uncommitted `.gitignore` line in your checkout hides. A file git tracks is never
   written over. A copy whose file your checkout no longer has, or that the worktree no
   longer ignores, is removed. Settings files, hooks and the rest of `.claude` are not
   copied. The worktree ignores every copy, so `git clean -fd` keeps them and `git add -A`
   does not commit them.
4. It runs the project's `setup` there, such as `uv sync`: the `setup` of the stage file's
   `[project]` table when it sets one, else the `setup` setting of the project's file.

The author starts only after `setup` exits 0, so no author works without the project's
dependencies. A `setup` that fails starts no author, and `temet-work status` shows a problem
naming the command, the worktree, the exit code and the last lines of its output.

When the issue finishes and its last agent leaves, temet-work removes a clean
worktree. If Git finds modified or untracked files, the worktree stays on disk
for inspection and the slot is free for another issue. Ignored files alone
do not keep a worktree. The same rule applies when you lower `authors`.

Under Problems, `temet-work status` names the machine, folder and path of each
dirty worktree seen during preparation or removal that no issue or running
agent holds. A new holder hides it. The next observation of a clean, missing
or removed worktree clears it. Editing files by hand does not trigger a scan.

Problems also names the repository, pull number and branch of an open pull
request an author submitted or opened on its assigned branch when no live
issue holds it. Another issue taking the pull, or an observed close or merge,
clears it. After review ends, updates depend on accepted pull request deliveries
or a later read such as `temet-work ci ISSUE --json`. The daemon leaves the
decision to close or merge a listed pull to you. Each daemon starts with
empty observations and forgets a project when it leaves configuration.

The branch stays in the checkout until a separate
[`temet-work tidy` run](commands.md#cleaning-up-finished-work) can verify that
the daemon made it here and merged the matching pull request. Tidy leaves
your checked-out branch, worktree files, local-only commits and branches
from before the daemon kept that evidence alone. An open pull or merge
request protects both its source and destination. A reopened issue needs fresh
evidence. A missing or changed branch creation entry in the local reflog also
protects the branch. Use `temet-work tidy PROJECT --dry-run` to inspect each checkout first.

Remote branch removal needs Git write access over HTTPS on the daemon machine.
For herdr process and tab cleanup, each selected machine needs Python 3 with
the standard library and access to its own herdr-core socket. A machine
that cannot verify its terminal inventory skips this cleanup.

### The main folder

With `authors = "main"`, the one author works in `path` itself, under the rules in "A project
worked in its main folder", above: it starts only while the checkout is clean and on its
default branch, and temet-work's only change there is switching it back to the default
branch after a merge or a close in the tracker.

### A checkout the daemon clones

A `[[project]]` or a `[[project.checkout]]` may give `folders_in` instead of `path`. Its
checkout is then `folders_in/ID`, the project's id under that folder: with
`folders_in = "/home/vimes/src"`, project `rota`'s checkout is `/home/vimes/src/rota`.
`folders_in` is a whole path, and the checkout it gives counts as a path in "No two authors
share a path", below.

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
folders_in = "/home/vimes/src"  # a folder the daemon clones the repository into, as folders_in/ID, when it is not there yet; instead of path
authors = 3  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[project.checkout]]
machine = "mac"  # another machine the runner knows that has a checkout of the repository
folders_in = "/Users/vimes/src"  # a folder on that machine the daemon clones the repository into, as folders_in/ID, when it is not there yet; instead of path
authors = 2  # how many authors work there at once, each in a worktree of that checkout; "main" for one in the checkout itself
```

When the checkout is not there, the preparation of the first author's folder on that machine
clones it before anything else:

1. It waits until the daemon has read the project's own `.temet-work/config.toml` from the
   code host once, so the clone gets the project's `setup`. That takes a few seconds after
   the daemon starts; until then `temet-work status` shows the author waiting for the file
   to be read.
2. It clones the repository from the code host's clone address
   (`https://github.com/ankh-morpork/rota.git`, or the host `GH_HOST` or `GITLAB_HOST`
   names) into a working folder beside the checkout, `folders_in/.ID.cloning`, through
   herdr-core on the checkout's machine. A private repository clones through git's own
   credential helper there; git is never left waiting for a password.
3. It marks the new clone as not yet set up, moves it to `folders_in/ID`, runs the
   project's `setup` there, and removes the mark once `setup` exits 0.
4. It then makes and readies the worktrees from the clone as for any checkout.

The checkout path holds a whole clone or nothing. A clone stopped part way, by the
600-second limit or a restart, leaves only the working folder, which the next try removes
first. A clone whose `setup` failed keeps its mark, and the next try runs `setup` there
before anything else. With `authors = "main"`, the clone is the main folder, and the main
folder's own `setup` runs in it.

A clone or `setup` that fails starts no author. `temet-work status` shows a problem naming
the step, the checkout and the last lines of its output, such as
``git clone https://github.com/ankh-morpork/rota.git into /home/vimes/src/rota exited 128;
its last lines: fatal: repository not found``, and the preparation is tried again a minute
later. When the checkout is there already, it is used as it is, and nothing is cloned.
Nothing temet-work does deletes the clone: lowering `authors` or removing the project removes
only worktrees. A `path` keeps its meaning: a checkout that must exist, which is never
cloned.

### No two authors share a path

The machine file is refused, at start and on each save, when:

- two checkouts on one machine have the same path;
- one checkout's path lies inside another's;
- a checkout's path lies inside the worktrees folder, or the worktrees folder inside it;
- a project's `path` is missing or is not a checkout of the project's repository;
- a project or checkout gives both `path` and `folders_in`, or neither;
- the checkout at `folders_in/ID` is there and is not a checkout of the project's
  repository.

Each refusal names both entries, or the path. An author never starts in a folder another
issue holds.

## Issue format

In `.temet/flow.toml`, put the required heading names in order under `[project]`.
The shipped flow and this repository use these settings.

```toml
[project]
issue_types = ["fix", "feat", "perf", "refactor", "docs", "test", "chore"]
issue_sections = ["What it is for", "What changes", "Done when", "Out of scope"]
filed_by = true
```

With `issue_types`, a new issue's title is `type: description`, such as
`fix: the gate stays open after dusk`. The type is one of the list, and the description has
at most 80 characters. The daemon refuses another title and says how to write it. On the
project's next sync it puts the issue's number in, as `fix(812): the gate stays open after
dusk`. It does the same for an issue filed in the tracker itself, unless someone outside the
project filed it. It writes each title once. A flow that omits `issue_types` takes any title and
changes none.

The daemon checks `file`, new mirror issues and analysts' code offers against
the destination project. Headings use `##` or `###`. Case and a trailing colon
do not matter. Lines inside fenced code blocks do not count. The investigator
and analyst briefs list the requirements for each destination. Where a project lists
`issue_types`, they also ask for a first section of one sentence: what happens now, and what
is expected instead. The daemon does not check that sentence.

A custom flow that omits `issue_sections` requires no headings. Independently,
omitting `filed_by` or setting it to false makes attribution optional. An issue created
with `write`, as the desktop app creates one on GitHub, needs no session line either. When true,
a standalone `Filed by session ID.` line is required. The daemon adds it for an
authenticated agent whose session it knows, keeps a matching line and refuses a
different identity. Other callers include the line in the body.

## Groups and stages

A group takes issues from its `projects`, its `areas` (each area's own issues and those of
its projects) and its `milestones`, first to last, or every issue when `milestones` is left
out. It does only the stages in `does`:

| Stage | What the group does |
|---|---|
| `refine` | Takes new issues, `refining_at_once` at a time, and starts a refiner on each to write its plan |
| `author` | Starts an author on a ready issue once a folder is free, and from then on holds the issue |
| `review` | Starts each reviewer named by the current stage |
| `arbitrate` | Starts the arbiter on a dispute or a block at the stage’s round limit, and when an agent asks it a question with `temet-work arbitrate` |
| `investigate` | Starts an investigator when its queue runs short, which reads the projects and files issues |
| `analyse` | Starts an analyst once every `analyse_every` days and when a score group's main score falls below its interval, while `analyst_budget` is above 0; it reads the scores and offers one change to try (see "Analyses" below) |

A group without `does` is refused. Two groups that do the same stage for the same project and
milestone are refused when the file is read, since only one group's agent can run a stage:

```text
groups planning and watch both refine rota's Next issues, but only one group's agent can run a stage: take refine out of one's does, or give them other projects or milestones
```

A group that leaves `milestones` out covers every milestone, so it shares a stage with any
group that does that stage for the same project.

An issue whose next stage no group does waits, and `temet-work status` and `temet-work
issue` say so, such as `no group authors rota's Next issues`, or `no group refines rota's
issues with no milestone` for an issue with no milestone.

### Stage dependencies

In `.temet/flow.toml`, a stage without `after` follows the previous stage in the file.
The first stage has no predecessor. Set `after = []` to start another root, or name
one predecessor with a string and several with a list. Names can refer to stages
declared later in the file.

For example, put these stages after the worktree session named `implement`.

```toml
[[stage]]
name = "security"
after = "implement"
reviewers = ["security-reviewer"]
rounds = 2
on_revise = "implement"

[[stage]]
name = "review"
after = "implement"
reviewers = ["code-reviewer"]

[[stage]]
name = "merge"
after = ["security", "review"]
merge = "squash"
```

Once implementation and the `check` commands of its stages pass, both reviews start together. Merge
waits for both approvals. Each stage counts only steps started after the latest
steps of its ancestors. A restart or arbitration in one review leaves the
other review's round alone.

If `security` asks for a revision in its first round, `implement` starts a new
round immediately. The daemon stops any reviewers still working on that change
and discards both approvals. Both reviews run again at the author's next `ready`.

An unknown predecessor, a cycle (including one through an omitted `after`),
a duplicate stage name or a malformed value such as `after = ""` appears in
Problems. The project runs on the default stages until the file is corrected.

### What a stage loads

Leave out `[stage.session]` to keep the runtime's usual loading defaults. Add
the table under a session or review stage in `.temet/flow.toml` to select what
loads on each fresh start and resume. The reviewers and the arbiter use the
same table. In a table, an omitted list means the same as an empty list.
This example gives the author the local `ask` server with the `code` kit,
one skill and no plugins.

```toml
[[stage]]
name = "implement"
checkout = "worktree"
program = "claude"

[stage.session]
mcp = ["ask"]
plugins = []
skills = ["rota"]
kits = ["code"]

[[stage.session.refuse]]
tool = "Bash"
match = '^sleep\s+[0-9]+\s*&&\s*gh pr view'
why = "Read the check result when it arrives."
```

Use literal names. Claude reads a strict MCP file with just the selected
servers. For each name the folder's personal entry wins, followed by the
project's `.mcp.json`, then the global personal entry. A project server needs
trust and approval. A missing, disabled or unapproved entry holds the start.
`kits` takes ask-kit domains or their aliases and needs `ask` in `mcp`.
Use installed plugin names including the marketplace, such as
`guild@watch`, and list plugin skills separately, such as `guild:ink`.
The check looks in the plugin's default folders and the skill directories
its manifest lists. It denies other skills by name, with and without
arguments. A plugin with its own servers, an implicit root skill, custom
command paths or skills the check cannot inventory holds the start.
The sandbox, existing denials, status line and team message hook still apply.

Each `refuse` rule matches the exact tool name and a Rust regular expression
in the Bash command or, for other tools, the compact JSON input. The first
match denies the call and gives the agent `why`. An unreadable rules file
also denies the call. An unmatched call passes silently. The project
supplies all rules.

Only Claude supports these session keys. A bad key, value or expression,
or a runtime that cannot apply the table, appears in Problems with the flow
file, stage and runtime. Correct the table or change that stage's runtime.
The next launch uses the correction. Running agents keep their settings.

### Waiting for a session to start

Even without a table, Claude, Codex, Gemini, OpenCode and Antigravity check the endpoint
on the selected machine with the launch account, folder and environment.
The check connects to the configured provider or its proxy, respecting
`NO_PROXY`. For Antigravity CLI that is the address in `GOOGLE_GEMINI_BASE_URL`, else
`https://daily-cloudcode-pa.googleapis.com`. It allows one second for the connection, then up to ten seconds
per named MCP server for initialization and a tool list. The server must
negotiate MCP `2025-06-18`, identify itself, advertise tools and return a
list whose entries have names and object input schemas. An empty list is
valid. The whole check has thirty seconds. A resume that falls back to a
fresh session checks the program it will start once.

If a target fails, the issue shows the target and when the daemon will try
again. That launch waits one minute, then two, four, eight, sixteen and
at most thirty minutes between attempts. Editing an issue title keeps
the same deadline. Other launches can proceed.
A failed check uses no start and leaves account health unchanged.
Restarting the daemon clears these waits.

### Review stages

Put a review between the plan and the first session with `checkout = "worktree"`
to review the plan. For example, after a session named `plan`:

```toml
[[stage]]
name = "plan-review"
reviewers = ["plan-architect", "plan-specialist"]
rounds = 2
on_revise = "plan"
```

The refiner must record the plan as a result note before submitting it for
review. The two reviewers start together in the readers folder. Each reads
its own instructions and that plan's result note. Both must approve. Dependencies can
stay open through planning, review and arbitration. They must close before the
daemon prepares the author's folder or starts the author, including after a
revision. Omit the stage to go straight from planning to implementation.

Each review stage has its own `rounds` limit, an integer from 1 to 255. It
defaults to 1. In the example the first REVISE returns to `plan`. A block in
the second round or a dispute in either round starts the arbiter. Without an
`arbiter` name the arbiter gets the default instructions.

By default `on_revise` selects the last session among the review's ancestors
in dependency order. It can name any ancestor, including another review. An invalid limit or
target produces a flow diagnostic in Problems. Returning to an earlier stage
invalidates its result and those of all its descendants. A final FIX sends
only the upheld points to that target. Once the fix is complete, the ruling
stands without another round of that review, including through CI repairs on
the same pull request. Other review stages still run. If the head changes
while a person is waiting to merge, the new head needs fresh approvals and passing CI.

A stage in `.temet/flow.toml` can choose its agents' runtime with `program`.
It can also set `model` and `effort`.

```toml
[[stage]]
name = "plan-review"
program = "claude"
model = "opus"
effort = "high"
reviewers = ["plan-architect", "plan-specialist"]
reviewer_models = { plan-specialist = "sonnet" }
arbiter = "arbiter"
```

In each round the architect uses opus and the specialist uses sonnet. The
arbiter uses opus if called. To choose a different runtime or effort for one
reviewer, replace its name in `reviewers` with a table. The list below starts
the architect on the stage runtime and the specialist on Codex.

```toml
reviewers = [
  "plan-architect",
  { agent = "plan-specialist", program = "codex", model = "gpt-5-codex", effort = "medium" },
]
```

A person's settings for the issue take precedence. Plan settings, experiment
values and the escalation ladder also take precedence over the flow file.
Reviewer settings take precedence over stage settings, then the group's agent
supplies the defaults. A reviewer's table supplies its model when both the
table and `reviewer_models` name one. A model tied to a particular `program`
only applies when that runtime runs the seat.

Problems names the stage and, for a reviewer choice, the reviewer whose value
was refused. A runtime missing from the build or an unsupported model or effort
falls back to the next applicable choice. The other valid settings still apply.
Problems also lists unknown reviewer table keys and names in `reviewer_models`
that do not appear in `reviewers`.

### Settings for one issue

An issue's role settings override the agent its group names. Set `runtime`, `model` or
`effort` with a command such as `temet-work set watch#12 --role author model opus`.
Working and fixing use the author's settings. The refiner, reviewer
and arbiter each have their own. The runtime must be in the build, and its model and
effort must be among the values it takes. Unsetting a value restores the stage's choice,
or the group's when the stage sets none.

A person's task-level `brief` adds up to 4,096 UTF-8 bytes to that role's instructions
for that issue, from its next start. It is kept in the daemon's settings, independently
of a client's workflow stages and of the project's instruction files. A running
session keeps the brief it started with.

In the desktop app, open an issue's Stages card and select a stage to edit its
definition. The first edit starts with the project's complete list, or the built-in
stages when the project has no list. If the issue already has its own stages, the
editor starts with those. A save changes the selected fields by stage identity and
keeps the other stages, the run switch and the stop stage. It gives the person
ownership of the list, including one the planner wrote. The editor leaves explicit
role settings and the task-level brief in the issue's settings. It copies neither
into the stage list. Role settings still take precedence. A stage that has started
keeps its instructions for that execution. Later stages and new rounds use the
updated definitions when they start.

A changed selection is ready to save immediately. Typing waits for a 700 ms
pause. The editor sends one guarded `SetWorkflow` at a time per issue. The
next edit uses the revision the daemon accepted. If the daemon refuses a change,
the app shows the reason, reads the issue detail once and keeps the draft until
you edit that field again. Clearing a list restores inheritance. The first edit
after a clear uses the revision and run controls saved by the clear.

### Taking issues and starting authors

A group that refines takes its projects' new issues in milestone order, then in the
tracker's order, each after the open issues it depends on: an issue in the group's first
milestone that waits on another is refined after that one. A group also takes the open issues
its own issues depend on, directly or through each other, when they are in a project or area
the group covers and no group's milestones take them, as an issue with no milestone or one in
`Later` that an issue in `First` needs. It holds such an issue while one of its issues still
needs it. A group that authors starts an author on a ready issue when one of the
project's folders is free (on the issue's `machine`, when that setting names one) and every
issue it depends on is done. A project with `authors = 2` has at most two
authors working at once. A folder whose issue has merged or been closed is not free while
that issue's author still runs, as when its stop failed. Reviewers and arbiters come from the
group that holds the issue when it does that stage, else from the group that does the stage
for the issue's project and milestone.

An issue depends on the issues its tracker links it as blocked by. On GitHub that is the
issue's blocked-by relationship (Relationships, in the issue's sidebar), which a sync reads for
each issue whose summary counts any; a "Depends on" line in its text does not count there. A
blocking issue of another repository is `owner/repo#4`. temet-work makes these links itself:
an investigator's `temet-work file --depends-on ISSUE` links the issue it files, and
`temet-work depend ISSUE ON` links an existing one, run by a person or by the issue's refiner
when its plan finds the issue waits for another (`docs/commands.md`). Jira takes both its "is
blocked by" links and the issues named on a line of the issue's text starting "Depends on" (see
Jira), and GitLab, whose links temet-work does not read, takes those lines alone. temet-work
makes no links in either: an investigator's `--depends-on` there ends the filed issue's text
with such a line instead. In such a line, `#491` is number 491 of the same project, and
an issue of another project or area has that project's or area's id, or its tracker's name for
it, before the number: `klatch#4` or `owner/repo#4`. The line may give its reason after the
issues it names, after a colon or in brackets, as `Depends on #390: it starts experiments` or
`Depends on #371 (its outcomes)`; an issue the reason mentions is not a dependency. A merged
pull request it names counts as done.
For a dependency the daemon has not synced, a sync asks the tracker of its project or area
whether it is closed. When no configured tracker can be asked about it, or the tracker answers
with an error, `temet-work status` lists the dependency under Problems with the reason, and
the issue waits. The dependency is also listed under Problems when the tracker says it is open
but a sync of its project or area, once one has worked, does not list it, as GitHub lists no
pull request among the issues. The daemon then never syncs it, and the issue waits on it.

### Out of scope

An issue leaves a group's scope when the group no longer lists its milestone, project or
area, because the issue moved or the group changed. An issue the group took because another
issue depended on it also leaves once nothing open depends on it any longer: the issues that
needed it merged or closed, or no longer depend on it. An agent already working on it
finishes its step: a refiner its plan, an author its change or the fixes it has heard, a
reviewer its round, an arbiter its ruling. After that the group does not start an agent on
it, send a fix or a new review round, or merge an approved change. The issue keeps its
work folders and its idle author, which hold its branch and what the author knew.
`temet-work status` and `temet-work issue` show its stage followed by "out of scope".
Three cases go differently:

- A refined issue no author has started on holds no agent or folder, so another group
  that authors it takes it, without refining it again.
- A refining issue whose refiner stops before its plan is in goes back to the new issues.
  It holds no refining slot while it is out, and is refined from the start when a group
  takes it.
- An issue with one of its pull requests merged finishes: the rest merge in the plan's
  order, then it is done and closed in its tracker.

When the issue is back in its group's lists it carries on from the stage it reached: the
agent that stage needs starts or is told, or the merge goes ahead. An issue with a plan is
not refined again.

### A milestone's run

A group's `milestones` say which milestones it works. A person's run of a milestone
(`temet-work milestone run`, `pause`, `resume` and `stop`, or the window's run button) sits
beside that list and changes none of it. A milestone is worked with its group until a person
runs it; then it is running, paused or stopped, and running may go up to a stage only. A paused
or stopped milestone, or one run past its stage, starts no new refiner, author, review round,
fix or merge on its issues with nothing merged; agents at work finish their stage. Another
milestone of the group is not affected, and a run does not move a milestone ahead of the group's
others. A hold of the daemon wins over every run: a held daemon starts nothing, whatever its
milestones' runs say. The issues of a milestone start in the order a person kept them in the
window (the `order` records of `issues/MILESTONE`), then in the tracker's order.

### The work queue and investigations

A group that refines or authors has a work queue: the refining, ready and new issues in its
scope (its milestones, projects and areas), meaning those it is refining or has refined and
not started, and those no group has taken yet. An issue moved out of them does not hold off
an investigator, and counts again once it is back. Refining and new issues count whatever
they depend on. A ready issue counts only while it would start once a folder is free, even
in a project with none yet, decided by the same rule that starts its author: its group
covers it and every issue it depends on is done. A group that only investigates
holds no issue, so its queue is the open issues of its projects and milestones, whichever
group holds them.

`temet-work status` lists each ready issue that would not start under Waiting, with a line
for each reason:

- `rota#44 waiting on rota#51, never synced`: the daemon holds no issue by that name, in the
  issue's own project or another, so nothing says it is done.
- `rota#44 waiting on rota#51, out of scope (Later is not a milestone of core)`: the
  dependency is open and in a milestone another group takes. The brackets say `no group covers
  it` when no group covers the dependency's project or area at all. A
  dependency on a repository that no project or area matches is one no group covers: no tracker
  is asked about it, and the line shows it as the issue's text writes it, such as `nowhere#5`.
- `rota#44 waiting on rota#51, not done (working)`: the dependency is open and in scope, at
  the stage in the brackets. It counts in its own place while it is new, refining or ready.
- `rota#44 waiting, out of scope (Later is not a milestone of core)`: the group no longer
  covers the issue itself, and no other group does. The brackets name what the group no longer
  lists: the milestone, the project or area, or, for an issue with no milestone, `it has no
  milestone`.

An open dependency in scope is followed to its own dependencies, and the line names the one
where that walk ends: one whose own open dependencies all lead back to it, as in a cycle,
where each of two issues names the other. `through rota#47` names the issues between when
rota#44 reaches it through rota#47. The issue counts again once nothing holds it: the
dependency is done or back in scope, the issue no longer depends on it, or the issue is back in its
group's lists.

When the queue of a group that investigates holds fewer than `queue_low` issues, the daemon
starts one investigator for it. Left out, `queue_low` is twice the folders of the group's
projects and of the projects in its areas, or 2 when they have none; 0 starts no
investigator. The next one starts once the queue is short again and `investigate_every`
minutes have passed since the last one ended: 120 when left out, and at least 1. A group
never investigated may start one at once. `temet-work status` shows how many issues the
group's queue holds, the count compared with `queue_low`, beside `queue_low` itself, and
`investigating: investigator-N` while one runs.

The investigator holds no folder and changes no file. It runs in the daemon's empty folder
for the group's first project, as a refiner or reviewer does (`docs/settings.md`, "Which
machine an agent runs on"). It reads each project's docs for planned work that is not built
and the open issues, and files an issue for each planned item no open issue covers
(`temet-work file`, `docs/commands.md`). It reads docs and code at the head of each
repository's default branch with `temet-work show` and `temet-work search`, as the other
readers do, not as a checkout's files stand. It makes no checkout or clone, builds nothing and
runs no tests. A project's `[investigate] focus` adds lines to its brief.

Each issue it files goes in the last milestone of the group's list unless it names another
the group takes, and is in the loop as soon as it is filed.

Closing an issue is how a person says no to it: the brief lists the issues a person closed in
the group's projects and areas, as many as fit, `temet-work closed GROUP` prints every one,
and the investigator files none of them again. The list holds issues the daemon saw open
while syncing. A close in the tracker counts as a person's unless the daemon made it after
the issue's last pull request merged, or one of the issue's pull requests had merged before
it, since a pull request can close its issue as it merges. For the same reason the daemon
ignores a close while the issue merges. Reopening a done issue clears the merge. A person who
wants a listed issue built reopens it.

The investigation ends when the investigator runs `temet-work investigated GROUP` or its
session ends. An idle investigator is reminded and then stopped after `remind_after` and
`reminders`, like any agent the loop waits on.

### Analyses

A group whose `does` names `analyse` runs an analyst, which reads the scores of the group's
projects and offers one change that should improve them. It starts only while
`analyst_budget`, in cents, is above 0; left out, it is 0 and no analyst starts. With a
budget, the first starts once the daemon has read the trends, the next `analyse_every` days
(7 when left out) after the last one started, and another sooner when a score group's main
score falls below its interval. Set them under `[settings]`:

```toml
# ~/.config/temet-work/config.toml
[settings]
analyst_budget = 300  # cents one analysis may cost, over all its analyst agents: 0, which starts no analyst, when left out
analyse_every = 7  # days between a group's weekly analyses, counted from the last start: 7 when left out
```

The analyst runs on the agent the group names for it, as `agents = { analyst = "deep" }`,
and only on a runtime that reports a running cost, Claude Code today; on any other it does
not start, and `temet-work status` lists why under Problems. It holds no folder and runs in
the readers' folder of the group's first project, as an investigator does. Its run stops
when its cost reaches `analyst_budget`, or 10 minutes after it started when no cost has
come. What it reads, what it may offer and the gates an offering goes through are in
`docs/commands.md`, "The analyst and its offerings"; `eval_main_score` and `eval_cost_ratio`
set what the analyst works on and what an offering may cost, and `replay_budget` what each of
its replays may spend (`docs/settings.md`).

## CI and merging

With `[checks] ci` set to true, temet-work reads the project's CI results from the code host.
After CI and review pass, the daemon runs the merge stage's `check` if configured, then
merges the pull request as `[merge] how` specifies. Each code review starts at the
author's `ready`, while CI runs on that round's change, and an approve given before CI finishes
merges nothing until it passes. Red CI sends the issue back to its author in the same round,
also after an approve, and the review runs again at the next `ready`. An approve counts for
the commit it was given on: the merge needs an approve and passing CI on the same commit, and
the reviewer that approved the earlier one reads only the commits since. With `ci = false` the
project has no CI, and the reviewer runs the plan's checks.

With `[merge] by = "person"` the daemon does not merge. An issue whose review approved and
whose checks passed waits in merging, and `temet-work status` shows it as waiting on a person,
with the address of the pull request to merge: for an issue with pull requests in several
repositories, the first one not yet merged, in the order the daemon merges them, and then the
next. The daemon goes on reading the pull requests as it does in review. When a person merges
them all, the issue goes on as after the daemon's own merge. A pull request a person closes
without merging goes back to its author with a point saying so, and the author's next pull
request replaces it. A commit pushed to the branch while the issue waits does not carry the
approval: the issue goes back to review as a new round, whose reviewer starts while CI runs
on the new commit. The setting is a person's to set, in
the project file or at any level `docs/settings.md` lists; an agent that sets it is refused.

After the merge the issue closes when its project's after-merge commands pass. With no
`run` stage, it closes immediately. Its author worktree is released at the merge; a main
folder is switched back to its default branch once its agents have stopped.

### Checks before review

Each project controls whether the daemon rebases its issue branches. In
`.temet/flow.toml`, set `rebase_before_review = false` under `[project]` to
leave the branch history to the author. The default is `true`. The runner
checks that the current branch is the issue's branch and refuses to
rewrite the default branch.

```toml
[project]
rebase_before_review = true

[[stage]]
name = "implement"
checkout = "worktree"
check = "make test"

[[stage]]
name = "review"
reviewers = ["code-reviewer"]
check = "make check"
timeout_minutes = 20
```

When the author runs `ready`, the daemon runs the worktree stage's `check`
at the submitted commit. A failure sends the last lines of output to the
author and counts as a send-back. The author resumes the same session when
it can be resumed. Submitting again while a command is outstanding is refused.

Before code review the daemon fetches the issue and default branches. It
rebases a clean, pushed issue branch that is behind the default branch.
The push uses `--force-with-lease` with the exact commit read from the remote.
If the remote changes, the push fails. An uncommitted change or an unpushed
commit goes back to the author. On a conflict the runner aborts the rebase
and returns one point naming the files. Neither case counts as a send-back.
Reviewers see which commits merged on the default branch. The
reviewers start once the code host has the new head, while CI runs on it.

The review stage's `check` runs after the rebase. A failure counts as a
send-back and goes to the stage named by `on_revise`, or the preceding
session stage when the key is absent. Parallel review stages share one
rebase per repository. All their checks must pass at the same head before
any code reviewer starts. Pushing another commit during review runs the
review checks for that repository at the new head without another rebase.
For an area issue, each repository supplies the command for the matching
stage name in its own flow file.

Both commands run in the issue's worktree on its machine with the commit as
`$1`. Each has a 60-minute timeout unless its stage sets a positive
`timeout_minutes`. A pass is reused for the same repository, command and
commit, even across stages. A session or review without an issue worktree,
such as plan review, reports its `check` in Problems and skips it. The merge stage has its
own check below.

### The merge stage's check

Set `check` on the first merge stage in `.temet/flow.toml` to test the change together with
the latest default branch. A `check` in `[project]` gives agents a command in their briefs.
Only the stage's `check` runs automatically before a daemon merge, even with `ci = false`.
The daemon skips it when `[merge] by = "person"`.

```toml
[[stage]]
name = "merge"
merge = true
check = "make check"
on = "morpork"
timeout_minutes = 60
```

`on` names a machine with a checkout of the project and defaults to the daemon's machine.
The runner fetches the default branch, checks out its current head in a detached worktree
called `merge-check` under the project's worktrees folder, and merges the reviewed pull
request head into it. Keep this worktree for the daemon. The shell receives the pull
request commit as `$1` and the default branch commit as `$2`. The command runs at nice 19
and, where available, under `ionice -c 3`. Set `timeout_minutes` to a positive integer.
It defaults to 60.

One issue at a time checks and merges in a project. The next waits until that merge
finishes or the issue leaves merging. A restart reuses a completed check for the same
issue and pair of commits. Before asking the code host to merge, the daemon fetches the
default branch again in its shared copy. If the branch moved, the same issue checks
again on the new head. This comparison requires the shared copy and cannot cover a push
between that last fetch and the code host accepting the merge.

A merge conflict, a nonzero exit or a timeout stops the merge. The issue goes back to
its author with a fix point and a result note containing the last 30 lines of output,
up to 4 KiB. If the runner cannot prepare the worktree, the daemon reports the problem
and retries.

### Commands before a merge

A `run` stage can start a flow, follow a session or review, or lead into a merge.
For example, run the integration suite after implementation and verify its
report before sending the change to review.

```toml
[[stage]]
name = "implement"
checkout = "worktree"

[[stage]]
name = "integration"
run = 'make integration'
check = 'test -s report.txt'
timeout_minutes = 90
on_revise = "implement"

[[stage]]
name = "review"
reviewers = ["vimes"]
```

Omit `on` to run on the daemon's machine. To use a configured checkout on
another machine, set `on` to its name. The runner uses a dedicated, detached
`run-<stage>` worktree under the project's worktrees folder. Issues using the
same stage in a project take turns in the group's issue order. The optional
`check` runs immediately after a successful `run`, with its files still in
place. Both commands run under `nice -n 19` and, where available, `ionice -c 3`.
Each has its own time limit, by default 60 minutes. The runner allows another
600 seconds for setup, so herdr runs the script in a terminal.

Before the first worktree session, the runner checks out `origin/<default>`.
After implementation, it waits for submission checks and any rebase, then
checks out the pull request head. A passing stage is reused at the same
head. A new head needs a new pass. A restart resumes the command step and
reuses its saved result if it finished.

Both shells get the commit as `$1` and `TEMET_WORK_COMMIT`. The runner also
sets `TEMET_WORK_PROJECT`, `TEMET_WORK_ISSUE` and `TEMET_WORK_STAGE`.

The result note includes `Exit: N` and the last 40 lines, up to 16 KiB.
A timeout reports exit 124. If either command fails, the issue goes back
to the nearest preceding session with those lines. This counts as a send-back.
Use `on_revise` to name a different ancestor. With no revision target the
issue stays at that stage and the daemon lists the failure in Problems.
A runner setup failure retries with backoff.

### Commands after a merge

A project's `.temet/flow.toml` can put a `run` stage after its merge stage:

```toml
[[stage]]
name = "merge"
merge = true

[[stage]]
name = "deploy"
run = './scripts/deploy "$1"'
on = "morpork"
timeout_minutes = 60
```

`run` is a shell command. `on` defaults to the daemon's machine. A named machine needs
a configured checkout of this project. A successful `run` can be followed by a `check`
in the same worktree. `timeout_minutes` is a positive integer and defaults to 60. Multiple
run stages downstream of the merge execute one at a time in dependency order,
each on its named machine. File order breaks ties between ready commands. A stage written with
`machine` must change that key to `on`.

The run shell receives the exact merge commit as `$1`. Forward it explicitly when the
command accepts a commit argument, as in the example. A script that fetches `origin/main`
without an explicit commit could otherwise deploy a newer merge. The runner does not
append arguments to the configured command.

The runner fetches the merged commit and checks it out in a dedicated detached worktree,
`after-merge-0` under the project's worktrees folder. Reserve `after-merge-N` for
the daemon while it finishes older batches. The command runs under `nice -n 19`,
and `ionice -c 3` where available.
It uses the named machine's existing credentials and environment.

One stage runs per project while merges and other issues continue. The command
and its optional check run in the same worktree. The check runs only after a
successful command. Each has the configured time limit.

The oldest eligible issue sets the next stage. Issues waiting for that same
stage share the newest merge they cover when the name, command, check, machine
and time limit all match. Each issue continues from that commit through its own
remaining stages. A result note records the stage and commit that actually ran.
An issue closes when all its pulls have merged and every required stage has
passed in each repository.

A failed or timed-out command or check reopens its issues. Each receives the
last 30 lines of output, capped at 4 KiB. Problems and the notify channel name
the failed stage. Its issues wait for a later compatible run to pass, or for a
person to start the stage again with `temet-work start ISSUE --stage STAGE`. That
run uses the issue's own merge commit. Other stages can proceed.

After a restart the runner reuses a saved result for the outstanding execution.
A fresh run at the same commit gets a separate result. A batch saved by an older
daemon finishes in its original order using the numbered worktrees and saved
results for its commands.

## A local code host and tracker

`repo = "local:NAME"` names a project kept in a folder, `$TEMET_WORK_LOCAL/NAME`, which the
`local` service reads as both its code host and its tracker:

| File | What |
|---|---|
| `issues.json` | its issues, each `{"key", "title", "text", "milestone", "closed"}`; the open ones are listed, and the milestones are those of its open issues |
| `pulls.json` | its pull requests, each `{"number", "branch", "head", "merged"}` |
| `repo.git` | the repository it is cloned from |
| `writes.jsonl` | each write it was asked for, one JSON line each (`{"write", "project", "on"}`) |

It takes no write: a comment, close, reopen, retitle, new issue or merge is refused and
added to `writes.jsonl`. A replay's daemon runs against it (`docs/commands.md`, "Replaying
a stage"), so nothing a replay does reaches a real code host or tracker. With
`TEMET_WORK_LOCAL` unset it finds no project.

## Jira

A project whose issues are in Jira Cloud names the tracker in its project file, with the
Jira project key:

```toml
# .temet-work/config.toml
[project]
tracker = "jira"  # the tracker that holds its issues, by its id in this build; the code host's own tracker when left out
tracker_project = "WATCH"  # the tracker's name for the project, such as a project key; the repository's name when left out
```

Its code stays where its `repo` in the machine file says. An area names a Jira project the
same way, in the machine file, with `tracker = "jira"` and `tracker_project = "WATCH"`.

The service calls the Jira Cloud REST API v3 with `curl`. The site and the sign-in come from
the daemon's environment, never from either file:

| Variable | Holds |
|---|---|
| `JIRA_URL` | the site, `https://your-site.atlassian.net` (it must be `https`) |
| `JIRA_USER` | the email of the account that owns the token |
| `JIRA_TOKEN` | an Atlassian API token |

A missing variable is a problem on the project that names it. Open issues are the project's
issues whose status category is not Done. An issue's first fix version is its milestone, so a
group's `milestones = ["Sign-in rework"]` names a version in Jira, and the milestones the
project offers are its unreleased, unarchived versions. An issue depends on the issues its text
names on a line starting "Depends on" and on those that block it with an "is blocked by" link.
Closing an issue takes the transition that leads to a Done status.

## GitLab tracker

A project whose `repo` starts with `gitlab:` takes its issues from that GitLab project when its
own file names no other tracker. Any project can name GitLab as its tracker in its project
file, with the full path, every namespace included, of the GitLab project that holds its
issues:

```toml
# .temet-work/config.toml
[project]
tracker = "gitlab"  # the tracker that holds its issues, by its id in this build; the code host's own tracker when left out
tracker_project = "ankh-morpork/watch"  # the tracker's name for the project, such as a project key; the repository's name when left out
```

`tracker_project` is needed only when the issues are kept in another GitLab project than the
repository. An area names a GitLab project the same way, in the machine file, with
`tracker = "gitlab"` and its full path as `tracker_project`.

The service runs `glab api`, as the GitLab code host does: `glab` signed in (`glab auth
login`) for the daemon's user, `GITLAB_HOST` for a host other than the one `glab` uses by
default, and no token in either file. Open issues are the project's open issues of the type
issue; incidents, test cases and tasks are left out. A project with 1,000 or more open issues
is not read and is listed as a problem, since a list cut short would read as the issues left
out being closed. An issue's milestone is its GitLab milestone, the project's own or one of its
groups', so a group's `milestones = ["Night shift"]` names either. The milestones the project
offers are the active ones of the project and its groups; GitLab before 16.7 lists only the
project's own, and there an issue in a group milestone names one the project does not offer.
An issue depends on the issues its text names on a line starting "Depends on": `#12` in the
same project, and `ankh-morpork/watch#12` in another, by its full path. GitLab's issue links
and merge request references such as `!12` are not read. The loop's comments are added as
notes, closing and reopening set the issue's state, a person's refine sets its title, and an
investigator's issue is filed in the project, in its milestone. GitLab has no webhook channel
here, so a GitLab project is read every `sync_every`.

## GitLab code host

A project whose merge requests are on GitLab says so in its `repo`, with the full path and
every namespace:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "gitlab:ankh-morpork/watch/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 2  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself
```

Its issues are read from GitLab ("GitLab tracker", above) unless the project's own file names
another tracker: `tracker = "jira"`, or `tracker = "github"` with the GitHub repository as
`tracker_project`. Builds before the GitLab tracker took no issues from such a project and
listed the problem `no tracker "gitlab" in this build` instead, so a GitLab project that was
listed in a group's `projects` then starts being worked once the daemon is upgraded. To keep
one idle, take it out of every group's `projects`.

The service runs `glab`, so `glab` must be signed in (`glab auth login`) for the daemon's
user, and no token goes in either file. It reaches the host `glab` uses by default; for
another one, set `GITLAB_HOST` for the daemon. A pipeline reads as failed as soon as a job
that may not fail has failed. A merge request is merged at once, in the way `[merge] how`
says, and `glab` is not asked to remove its source branch. After one repository of an area's
issue merges, the next waits for the newest pipeline of that commit on the target branch; one
held at a manual job has not passed and is listed as a problem until someone runs the job.

## A webhook channel

Without a channel, the daemon reads each project on a timer: its issues and milestones every
`sync_every` (60 s), and each pull request in review every `ci_every` (30 s). Each of those
reads is conditional, so an unchanged answer costs no rate limit, but it is still a request.
A project on GitHub can name a webhook channel instead. While the channel is connected, the
project is read only when a delivery says something changed, so a project where nothing
changes makes no request to GitHub.

The channel is an address that streams each delivery GitHub posts to it, as
[smee.io](https://smee.io) does, or a smee server you run yourself. temet-work does not make
the channel or the webhook. To set one up for `ankh-morpork/watch`:

1. Make a channel: open `https://smee.io/new` and copy the address it sends you to, such as
   `https://smee.io/AbCdEf123`. Anyone who has the address can read what goes through it, so
   keep it as you would a password.
2. Make a secret, and write it to the file the daemon reads it from, readable by you only:

   ```sh
   mkdir -p ~/.config/temet-work/webhook-secrets/ankh-morpork
   openssl rand -hex 20 > ~/.config/temet-work/webhook-secrets/ankh-morpork/watch
   chmod 600 ~/.config/temet-work/webhook-secrets/ankh-morpork/watch
   ```

   The folder is `$XDG_CONFIG_HOME/temet-work/webhook-secrets/OWNER/NAME`
   (`~/.config` when `XDG_CONFIG_HOME` is not set).
3. Add the webhook in the repository's settings, under Webhooks: the payload URL is the
   channel's address, the content type `application/json`, the secret the file's text, and
   the events Issues, Issue dependencies, Milestones, Labels, Pull requests, Pull request reviews, Check runs,
   Check suites, Workflow runs, Statuses and Pushes. With the GitHub CLI:

   ```sh
   gh api -X POST repos/ankh-morpork/watch/hooks -f name=web -F active=true \
     -f 'config[url]=https://smee.io/AbCdEf123' -f 'config[content_type]=json' \
     -f "config[secret]=$(cat ~/.config/temet-work/webhook-secrets/ankh-morpork/watch)" \
     -f 'events[]=issues' -f 'events[]=issue_dependencies' -f 'events[]=milestone' -f 'events[]=label' \
     -f 'events[]=pull_request' -f 'events[]=pull_request_review' -f 'events[]=check_run' \
     -f 'events[]=check_suite' -f 'events[]=workflow_run' -f 'events[]=status' \
     -f 'events[]=push'
   ```

4. Set the project's `webhook_channel` in the machine file, or with `temet-work set watch
   webhook_channel https://smee.io/AbCdEf123`:

   ```toml
   # ~/.config/temet-work/config.toml
   [[project]]
   id = "watch"  # a short name, used in issue ids such as rota#12
   repo = "github:ankh-morpork/watch"  # the code host and its name for the repository, as host:owner/name
   path = "/home/vimes/src/watch"  # the person's own checkout of the repository on this machine
   webhook_channel = "https://smee.io/AbCdEf123"  # the address the repository's webhook deliveries stream from; its issues and pull requests are read on a timer when left out
   ```

`webhook_channel` is read for a project only, and only a person sets it. What each delivery
leads to:

| Delivery | Read |
|---|---|
| `issues`, `issue_dependencies` (a blocked-by link added or removed), `milestone`, `label` | one sync of the project's issues and milestones |
| `pull_request`, `pull_request_review`, `check_run`, `check_suite`, `workflow_run` | each pull request in review that it names, with its CI while its round's CI has not finished |
| `status`, and CI that names no pull request, as for a fork's | each of the repository's pull requests in review |
| `push` to the default branch | each of the repository's pull requests in review, which may now conflict: at once, and again `ci_every` later, since GitHub works the conflict out after the push and sends no delivery when it has; and the main pipeline an issue that merges waits on |
| `check_suite`, `check_run`, `workflow_run` or `status` on the default branch | the main pipeline an issue that merges waits on, which is not read on the timer while it runs and the channel is connected |

Review and merge decisions use GitHub's REST API. Accepted deliveries also
feed repository changes. A `pull_request` delivery can update Problems with
its state and same-repository branch without starting a read. A delivery whose
`X-Hub-Signature-256` does not match the secret is dropped, logged on standard error and listed
under Problems until one that matches comes. When the secret file is missing, deliveries are
taken unsigned. A forged delivery can then affect the listing and trigger reads.

The daemon connects to each channel once, however many parts follow it. While the connection is
down, as when the daemon starts or the channel drops, the project is read every `sync_every`
and `ci_every`, and the connection is tried again after 1 s, then after twice as long each time, up to a minute.
Each time it connects, the project is synced once, and each of its pull requests in review is
read once, for whatever came while it was down. A pull request that enters review, or starts a
new round, while the channel is connected is read once at once, since its delivery may have
come before. `temet-work status --json` gives each project's channel as `connected` or `lost`.
A project without a channel is read every `sync_every` and `ci_every`, as before. So is a read
that failed while the channel is connected, until it works. A pull request whose read found no
CI run is read once more `ci_every` later, since no delivery may come for it: CI that skips the
change, as for one that touches only docs, or a pull request that conflicts, starts no run.
So is one whose second read found none either, once its project's `ci` is set to false, as the
problem line asks: that read reports its checks as passed.

## Notices to a webhook

A project can send what happens to its issues to a webhook, such as a Slack channel's incoming
webhook, so a person learns an issue is waiting on them without opening the app. The daemon
posts one message:

- each time one of the project's issues changes stage, with the stage it left and the one it
  entered (with the round, for review and fixing);
- each time an agent records a decision with `choose` on one of its issues, with the question
  and the option taken;
- each time a notice begins (`docs/commands.md`, "Notices"), with the notice's text alone: a
  start that failed, a stage held for a person, such as a pull request to merge, a stage file
  that does not read, a problem line, or a scheduled run that failed or was missed. For a
  failed issue summary it leaves out what the program wrote. A notice
  about a project goes to that project's webhook. One about no project goes once to every
  distinct webhook any project names. A notice that stays, changes its text, is dismissed or
  ends sends nothing more; a condition that clears and comes back sends again.

The daemon whose change began the notice posts it, once the change is in the database. A
restart, or another daemon that hears of the notice, posts nothing.

A stage or decision message holds the project, the issue's id, title and address, and the address of
each of its pull requests, where the tracker and the code host give one. It holds no issue
text, review point, plan, brief or reason. A replay of the event log at start, and an issue
first seen by a sync, send nothing.

The address of an incoming webhook carries its key, so the configuration never holds it.
`notify` names the environment variable or the file that holds it, `env:NAME` or
`file:PATH`, and the daemon reads it at each post, so a new address needs no restart. A file
may be read by its owner only (`chmod 600`). A literal address is refused.

1. Make an incoming webhook in Slack (an app with *Incoming Webhooks* on, added to the
   channel), and copy its address, `https://hooks.slack.com/services/...`.
2. Put it where the daemon reads it: in the daemon's environment, as
   `Environment=WATCH_HOOK=https://hooks.slack.com/services/...` in
   `~/.config/systemd/user/temet-workd.service.d/notify.conf`, or in a file only you may read.
3. Name it in the machine file, or with `temet-work set watch notify env:WATCH_HOOK`:

   ```toml
   # ~/.config/temet-work/config.toml
   [[project]]
   id = "watch"  # a short name, used in issue ids such as rota#12
   repo = "github:ankh-morpork/watch"  # the code host and its name for the repository, as host:owner/name
   path = "/home/vimes/src/watch"  # the person's own checkout of the repository on this machine
   notify = "env:WATCH_HOOK"  # where the project's notices go: env:NAME or file:PATH, the variable or file that holds the webhook's address; none are sent when left out

   [[project]]
   id = "clocks"  # a short name, used in issue ids such as rota#12
   repo = "github:ankh-morpork/clocks"  # the code host and its name for the repository, as host:owner/name
   path = "/home/vimes/src/clocks"  # the person's own checkout of the repository on this machine
   notify = "file:/home/vimes/.config/temet-work/clocks-hook"  # where the project's notices go: env:NAME or file:PATH, the variable or file that holds the webhook's address; none are sent when left out
   ```

`notify` is read for a project only, only a person sets it, and the project's own
`.temet-work/config.toml` does not read it. The body is `{"text": ...}` with `Content-Type:
application/json`, which Slack shows as it is; `&`, `<` and `>` are escaped, so a title such as
`<!channel>` mentions no one.

Each message goes in its own POST, one at a time for each webhook and in order, with a
10-second timeout. One that fails (no connection, no answer in time, or an answer that is not
2xx) is tried again 10 s, a minute and five minutes later. After the fourth failure it is
dropped, and Problems lists `notify` with the reference, the status or error kind and the
message dropped, never the address. A variable that is not set, or a file that is missing or
that others may read, drops the message at once with the same line. The next post that works
clears it, and so does a change that leaves no project naming that reference: `notify` set to
another, unset, or its project taken out. At most 100 messages wait for one webhook; past that the oldest is dropped with the
same line. Messages not yet posted are lost when the daemon restarts; the notice itself stays in
`temet-work notices`. A post whose answer was lost may arrive twice. None of this holds up the
loop: posts run away from it, and nothing waits on them.

## Changing the machine file while the daemon runs

The daemon watches the file's folder (inotify on Linux, kqueue on macOS), so a save is applied at once,
however the editor saves: by writing the file, or by renaming a new file over it. On macOS
a save that writes the file in place is read 100 ms after its last write, because kqueue does not
say when a file is closed. A writer that pauses longer than that in the middle of a write is read
part written, and the daemon applies what it read until the next write puts the rest back; a
save that renames a finished file over the old one is always read whole. A file
that is a link is followed, and a save to the file it points at counts too. The daemon
reads the text and applies only what differs from the file it last applied, so a save
that changes nothing logs nothing. When the kernel drops events it could not queue, the
daemon reads the file again in case one of them was a save. `temet-workd --once` does not
watch.

A saved file the daemon refuses changes nothing: one it cannot read, one that does not
parse or holds a key it does not know, one in the old shape, one that names a value that is
not true of this machine (what `temet-work check` names), and one that would leave the build
unable to start. What stops the daemon at start is refused whole on a save, so no part of
such a file is applied. The daemon keeps the file it last applied and lists the reason under
Problems, in `status` and in the desktop app, as `config: PATH: REASON; the daemon keeps the
file it last read`. The next good save applies and clears it. Run `temet-work check` before
you save to see what the daemon would say.

A save that changes `web` is not applied: the status page's address is read at start, so a
new or removed `web` takes effect when the daemon starts again (`docs/commands.md`, "The
status page").

A save that changes `daemon_host` applies it too: the next agent started on another
machine reaches the daemon by the new name. An agent already running there keeps the
name it was started with.

A save that changes `listen` applies at the next start: the daemon keeps listening where it
started, and prints `listen changed in PATH; it applies when the daemon starts again`. A new
token from `temet-work token --new` or a new certificate and key from
`temet-work token --tls --new` takes effect on the next connection without a restart.

Changing the file is not the only way. A person's `temet-work project remove|set`,
`group add|remove|set` and `agent add|remove|set`, their MCP tools, and the Manage view of the
desktop app each send one command (`docs/commands.md`, "Changing what the machine runs"). The
daemon makes the command as an edit of the text it last applied, which keeps your comments, the
order of the entries and every key the command does not name; checks the result as it checks a
save, with what `temet-work check` says; writes the file; and applies it, so a command and a
hand save make the same events and the same refusals. A command that is refused changes
nothing and writes nothing. A file saved by hand and not yet applied, or refused, stops the
next command, which says so: put the file right first. A file that is gone does not stop the
daemon: it keeps running on what it holds, and the next command writes the file again. Only
what the entries list is in the file this way: `[settings]`, machines, accounts, areas and
variants stay as you keep them in the file.

The watch reads the file once as soon as it is in place, so a save made while the daemon
was starting is applied too. When the watch stops, as when the file's folder is removed,
`config` under Problems says so, and a later save is not applied until the daemon starts
again.

Each project, folder and group in the file becomes an event in the log the first time the
daemon reads it, and again when the daemon finds it changed. The folders are the worktrees
and main folders the projects' `authors` give, with ids such as `rota/1`, `rota/main` and
`rota@mac/1`. One the file no longer lists is removed by an event too (`FolderRemoved`,
`ProjectRemoved`, `GroupRemoved`), and what is in the loop finishes first:

- A removed folder that an issue holds stays until that issue lets it go and no agent
  that held it still runs. No new author starts in it. Then a main folder goes, and
  temet-work removes a clean author worktree (`WorktreeRemoved`) or leaves a dirty
  one on disk (`WorktreeLeft`). A free one is handled at once. Other failures, as on
  a machine that cannot be reached, appear under Problems. Retries start after a
  minute and double up to thirty minutes. A removal lost to
  a restart is asked for again. Until the removal is done no author is given the worktree or
  its path, even when the file lists it again, as after lowering `authors` and raising it
  back; then it is free, and the next author's preparation makes it anew. When what is at the
  worktree's path is not a worktree of the checkout at `path`, as when the checkout was
  deleted, or cloned again in place, or a plain folder was left there, the removal deletes
  that one folder, and a preparation deletes it and makes the worktree again. temet-work
  deletes a folder only under its worktrees folder (the daemon's, or the project's `worktrees` folder in the checkout for an issue's worktree), never one reached through a symbolic link,
  and a project's `id` is a plain name (letters, digits, `-`, `_` and `.`, starting with a
  letter or a digit), so its worktrees stay inside that folder. A removal that can never be done is not asked for again: once the file no
  longer lists the project, the worktree is tried once and the folder goes; and a removal that
  fails while the file lists no checkout on its machine any more, as when the machine is
  retired, is given up (`WorktreeLeft` in the log) and the folder goes. What is left on that
  disk is yours to delete.
- A main folder whose switch back is still owed when the file no longer lists it, or lists it
  at another path, is not switched back: the switch back is there so the next author can
  start, and none will start there.
- A removed group takes no new issue and starts no investigation. Its issues in the loop
  (refining, ready, or further on) finish, and then it goes. Its new issues stay new.
- A removed project's issues are no longer synced or taken for refining. Those an agent
  works on finish, their pull requests merge and their issues close in the tracker as
  before, even though no group lists the project any more. They keep the settings they had
  (`[project.settings]`, `[[milestone]]` and the project file's), so they merge as they would
  have. Then it goes, with its new and ready issues, which no folder is left for, its
  milestones and those settings. A setting a person gave it with `temet-work set` stays, for
  when the project is listed again.
- `temet-work status` marks what is still finishing: `; leaving` at the end of a project's
  or group's line, and a `Leaving` section listing each folder with the issue or agent that
  holds it, or that its worktree is being removed. `status --json` gives a group
  `"leaving": true`.
- Your own checkout at `path` is left alone: the daemon only stops using it, and removes
  the readers' worktree it made of it (`readers` in the worktrees folder) with `git worktree remove
  --force` and `git worktree prune`, once no reader runs there. The removal is asked for
  once; a failed one is listed under Problems, and what it left is yours.
- Listing the item in the file again adds it back, while it is still finishing or after
  it has gone.

## A machine file in the old shape

A machine file written before the two files existed has `[[folder]]` entries, groups without
`does`, a group's `model`, or a project with `name` and no `repo`. The daemon does not start
on one. It stops with one message that names each old key and the key that replaced it:

```text
/home/vimes/.config/temet-work/config.toml: this file is in the shape before temet-work#271, which this build no longer reads; docs/configuration.md shows the new one. Replace:
- [[folder]] (rota-1, rota-2): each [[project]] says how many authors work at once with authors = N, each in a git worktree temet-work makes of its path, or authors = "main" for one author in path itself
- [[project]] rota name: repo = "github:ankh-morpork/rota", the code host and its name for the repository, and path, the person's own checkout
- [[project]] rota tracker: [project] tracker in the project's own .temet-work/config.toml; the code host's own tracker when left out
- [[group]] night has no does: name the stages it runs, such as does = ["refine", "author", "review", "arbitrate"]
```

The same holds for `code_host`, `ci`, `deploy`, `verify` and `run_in` on a project. A save of
such a file while the daemon runs is refused, and the daemon keeps the file it last applied.
An event log written before the change still replays: the old folders, which the new file
does not list, leave once their issues finish, and no issue changes stage.

## A checkout on another machine

An author can work on another machine, in a worktree of a checkout there. List that checkout
under the project, and say how the other machine reaches the daemon:

```toml
# ~/.config/temet-work/config.toml
daemon_host = "hex"  # this machine as other machines reach it over SSH; needed when a checkout is on another machine

[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 2  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[project.checkout]]
machine = "mac"  # another machine the runner knows that has a checkout of the repository
path = "/Users/vimes/src/rota"  # the checkout on that machine
authors = 2  # how many authors work there at once, each in a worktree of that checkout; "main" for one in the checkout itself
```

`temet-work` must be on the `PATH` of the other machine, as an agent's own commands run
there. A Claude Code agent's status line runs `temet-work statusline claude` there too, which
keeps the session's cost; without it the agent shows no cost. An Antigravity CLI agent's status
line runs `temet-work statusline agy` there, which keeps the id of its conversation. With no
`temet-work` on the `PATH`, or one too old to know that command, an agent whose program was
lost starts fresh instead of carrying on its conversation.

A person who works on the other machine too runs a person's commands from there (`hold`,
`move` and the rest) with a copy of the daemon's person-token file,
`~/.config/temet-work/person-token`, mode 0600, at the same path there. Copy it only to
machines where a person works, never to one where only agents run: an agent on a machine
without the file has no way to run a person's command.

`machine` is a machine herdr-core knows (`hc machine add`). A project lists one checkout per
machine, and `local`, the daemon's own machine, is the project's `path`. A checkout may give
`folders_in` instead of `path`, and the daemon clones it there ("A checkout the daemon
clones", above). `authors` works
there as on this machine, and is 1 when left out. temet-work makes, readies, sets up and
removes that machine's worktrees through herdr-core with the same steps as on this one. It
makes them at the path they have on this machine, under the daemon's worktrees folder
(`/home/vimes/.local/state/temet-work/worktrees/rota/1`, with the folder id `rota@mac/1`), so
that machine's user must be able to make that path.

The daemon starts the agent through herdr-core on `machine`, with `TEMET_WORK_DAEMON=ssh://hex` in its
environment (`ssh://hex/PATH/TO/daemon.sock` when this daemon was started with
`TEMET_WORK_SOCKET`, so a second daemon on the same machine is reached too; the path
after the host is the daemon's socket there, and none means its default). Every `temet-work` command the agent runs then goes over
`ssh -o BatchMode=yes hex temet-work relay --build BUILD --host NAME [--socket PATH]`,
which hands the request to the daemon's local socket when `BUILD`, the build of the agent's
`temet-work`, is the build of the running daemon. No port is opened and no new
secret is made. `BatchMode` makes a missing
key fail with ssh's own error instead of waiting for a password. With no `daemon_host`
the daemon starts no agent on another machine and lists a problem naming `machine` and
`daemon_host`, because the daemon's own name is often not one the other machine can
resolve.

The other machine needs five things, and each has a command that checks it:

| Needs | Check |
|---|---|
| SSH access from the daemon's machine | `ssh -o BatchMode=yes mac true` on the daemon's machine |
| SSH access back to the daemon's machine, under the name in `daemon_host` | `ssh -o BatchMode=yes hex true` on the other machine |
| `temet-work` on the `PATH` a non-interactive SSH session gets, and on the one herdr-core runs programs with there | `ssh mac temet-work parts` and `hc exec --on mac temet-work parts`, and `ssh hex temet-work parts` from the other machine |
| `temet-work` at the daemon's build | `ssh mac 'TEMET_WORK_DAEMON=ssh://hex temet-work status'`: at another build it is refused, naming both builds |
| The checkout at `path`, and the agent runtime (such as `claude`) | `ssh mac 'cd /Users/vimes/src/rota && git status -sb && command -v claude'` |

With `hc` on that same herdr-core `PATH` as well, an account paused at its usage limit can
open while the turn that tests it there still runs (`hc exec --on mac hc --version` checks
it). Without it the account opens when that turn ends.

The build is the full hash of the commit the program was built from, with `-dirty` when a
file it is built from (`src`, `crates`, `Cargo.toml`, `Cargo.lock`, `.cargo`, `build.rs`)
differed from that commit.
`temet-workd --build` prints the build of the installed binary, which is the running
daemon's only until the next install. `temet-work` has no flag that prints its own, so
the check is that `temet-work relay` on the daemon's machine does not refuse it. The relay
asks the running daemon its build, so the build of the `temet-work` that runs the relay
makes no difference. The refusal is one line that names the running daemon's build,
`refused: temet-work on mac is build X, the daemon is build Y: update it`. A `temet-work`
too old to send its build is refused as build `unknown` on `the other machine`. Two
clones of one commit give the same build, and a changed file outside those, such as
`.temet/flow.toml`, leaves it clean.

So the other machine's `temet-work` must be at the daemon's build. The relay checks that
only once an agent runs there. A `temet-work` older than the trust step below fails at
that step, before any agent starts, so the relay's refusal is never reached.

A daemon started from a `temet-work` too old to say its build gets no command from another
machine until it is restarted. The command is refused with
`refused: the daemon at PATH does not say its build: it was started from an older temet-work; restart it`.

Before each agent starts in a folder on another machine, the daemon trusts the folder
there: herdr-core runs `temet-work trust-folder claude PATH` on that machine, with no
shell, and with `CLAUDE_CONFIG_DIR` when the daemon has it. That command marks the folder
trusted in the machine's own `.claude.json`, as the daemon does for a folder on its own
machine, and writes nothing when the folder already is. The daemon's log has a line for
each step, in this order:

```text
trusted: /home/vimes/.local/state/temet-work/worktrees/rota/1 on mac, for author-1
started: author-1 on mac in /home/vimes/.local/state/temet-work/worktrees/rota/1 (terminal mac/t3)
```

When the step fails, no terminal is started, and the start is listed under Problems in one
line naming the folder, the machine and the reason, such as the command missing from the
`PATH` herdr-core uses there:

```text
run author-1: cannot trust /home/vimes/.local/state/temet-work/worktrees/rota/1 on mac: temet-work is not on mac's PATH for programs herdr-core runs there; `hc exec --on mac which temet-work` checks it
```

A `temet-work` there with no `trust-folder` command is reported as older than the daemon,
and the line names the daemon's build, the one to update it to:

```text
run author-1: cannot trust /home/vimes/.local/state/temet-work/worktrees/rota/1 on mac: temet-work on mac is older than this daemon (build Y): update it
```

Any other nonzero exit ends with the first line the command wrote to standard error, such as
`temet-work exited 1 on mac: /Users/vimes/.claude.json is not a JSON object`. The agent is
logged as not started (`AgentNotStarted`), which counts toward no limit, and a minute later the
daemon starts a fresh one; the line goes once a start succeeds.

Once a minute the daemon also reads each live agent's session on its machine the same way:
herdr-core runs `temet-work agent-usage RUNTIME ...` there, which reads the agent's Claude Code
transcript or Codex rollout in that machine's own user files and prints the agent's context
and usage. For an Antigravity CLI agent it prints only the conversation's id, from the record
its status line kept there, and it stops once that id is found. A `temet-work` there without the
command, or a machine that cannot be reached, leaves the agent's last reading as it was, or its
context and usage cells empty, and is listed under Problems as `read usage of AGENT`.

A refiner, reviewer, arbiter or investigator on another machine runs in the readers' folder of
its project on that machine: `readers` in the worktrees folder of its checkout there, else the
daemon's empty folder at the same path as on the daemon's machine (`readers/PROJECT` beside
the event log), so that machine's user must be able to make that path. Where that machine has
a checkout of the project, herdr-core first runs the worktree script there, which makes the
folder a worktree of that checkout ("Where authors work", above). Then herdr-core runs
`sh -c 'mkdir -p -- "$1" && shift && { [ $# -eq 0 ] || exec "$@"; }' sh PATH`
there, followed by the trust command when the runtime has one. It makes the folder, then
trusts it. A folder already there is left as it is. The program is `sh`, so a failure line
names `sh`, and ends with the first line the failing step wrote to standard error.

The daemon does not answer Claude Code's other first-run prompt, "Allow this read outside
the working directories?". On a new machine, start `claude --permission-mode auto` once in
a worktree and answer it with "Yes, and keep allowing": an unattended agent stops at
that prompt on its first read outside the folder.

A failed hop says which step failed in one line: `could not connect` (ssh, either
direction), `no answer within 60 s`, `temet-work is not on the other machine's PATH`,
or `no temet-work daemon answers at ...` (the daemon is not running there). A refusal
from the daemon is a refusal, as for a local agent.

A hop has three time limits:

| What stalls | Limit | The message |
|---|---|---|
| Connecting to the host (`ConnectTimeout=10`) | 10 s | `ssh HOST: could not connect: ...` |
| An open link that goes silent (`ServerAliveInterval=15`, `ServerAliveCountMax=2`) | about 45 s of silence | `ssh HOST: could not connect: Timeout, server ... not responding.` |
| Anything else, from the start of the hop to its end | 60 s | `ssh HOST: no answer within 60 s` |

The 60 s limit counts the whole hop, so a link that drops more than about 15 s into a
request ends with that message. temet-work passes the three `-o` options on the command
line, so they win over `~/.ssh/config`. After `no answer within 60 s`, or a link that
dropped in the middle of a request, the daemon may already have applied the command:
run `temet-work issue ISSUE` before you send it again.

To send one command from your own shell the same way: `TEMET_WORK_DAEMON=ssh://hex temet-work status`.

## Reaching the daemon over TCP

Each TCP command opens a connection to the daemon without starting an SSH process. Use
TLS to encrypt the tokens, requests and replies. The daemon keeps its local socket open
and handles commands from both in the same loop.

1. On the daemon's machine, run `temet-work token` if you need a TCP token. It writes
   256 random bits as hex to `~/.config/temet-work/token`, mode 0600. If you set
   `XDG_CONFIG_HOME`, use `$XDG_CONFIG_HOME/temet-work/` for all the files here.
2. Run `temet-work token --tls` on that machine. It writes a self-signed certificate
   (`tls.crt`) and its private key (`tls.key`) beside the token, both in PEM format
   with mode 0600. It prints the certificate's SHA-256 fingerprint and a `listen` line.
3. Put that line at the top level of the daemon's machine file, replacing any existing
   `listen`. Substitute the daemon's IP address and port for `HOST:PORT`, then restart
   the daemon. For example, with the default configuration folder you can use

   ```toml
   listen = { address = "100.64.0.2:7420", certificate = "~/.config/temet-work/tls.crt", key = "~/.config/temet-work/tls.key" }
   ```

4. Use a trusted channel to copy the TCP token to the client's own token file, mode
   0600, and give the client the fingerprint printed on the daemon's machine. Keep
   `tls.key` on the daemon. The client takes `TEMET_WORK_TOKEN` in preference to its file.
5. On the client, replace `HEX` with the fingerprint and run

   ```sh
   export TEMET_WORK_DAEMON='tcps://100.64.0.2:7420?sha256=HEX'
   temet-work status
   ```

You can also put the fingerprint alone in `tls-fingerprint` beside the client's token
file and use `tcps://100.64.0.2:7420`. A fingerprint in the address takes precedence.
Use 64 hex digits in either case, optionally separating pairs with colons. The client
checks the certificate and the daemon's handshake signature before sending the token.
If the fingerprints differ, verify the new value on the daemon's machine before
changing the client's copy.

To rotate the certificate, run `temet-work token --tls --new` on the daemon's machine
and give each client the new fingerprint. The daemon reads both files for every new
connection. Existing connections stay open. To rotate the TCP token independently,
run `temet-work token --new` and copy the new token to each client.

The listener takes an IP address with a port, including IPv6 in brackets such as
`[fd7a::1]:7420`. The daemon refuses a host name, a missing or mismatched certificate
and key, and a token or private key open to other users. A table requires both files
and accepts only TLS. Changing the address or the file paths requires a restart.

The string form `listen = "100.64.0.2:7420"` and `tcp://100.64.0.2:7420` use plain
TCP. Use them only on a private network that encrypts the traffic, such as a tailnet.
A plain client sends its tokens in cleartext even if the listener rejects it.

Both transports require the daemon's build. The TCP token admits the connection.
Each agent command still needs the agent's secret, and commands such as `hold` and
`move` need the person token. Keep the person token off machines used only by agents
(see [How the daemon knows who sent a command](commands.md#how-the-daemon-knows-who-sent-a-command)).

## Sending work to one machine

The `machine` setting (`docs/settings.md`) names the machine whose folders an issue's authors
may be given, and the machine its other agents run on. Here `rota` has a checkout on the
daemon's own machine (`local`, whatever its host name) and one on a Mac. The authors of the
issues in milestone `Clacks rework` work on the Mac. The table is for authors only, so that
milestone's refiners, reviewers and arbiters stay on the daemon's machine, where an agent
other than an author runs when `machine` names none:

```toml
# ~/.config/temet-work/config.toml
daemon_host = "hex"  # this machine as other machines reach it over SSH; needed when a checkout is on another machine

[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 1  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[project.checkout]]
machine = "mac"  # another machine the runner knows that has a checkout of the repository
path = "/Users/vimes/src/rota"  # the checkout on that machine
authors = 2  # how many authors work there at once, each in a worktree of that checkout; "main" for one in the checkout itself

[[milestone]]
of = "rota"  # the project or area whose tracker names the milestone
name = "Clacks rework"  # the milestone, as its tracker names it

[milestone.settings.author]
machine = "mac"  # the machine an agent runs on: any with a checkout for an author, and this one for the others, when left out

[[agent]]
id = "deep"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "opus"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "watch"  # a short name
projects = ["rota"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent
agent = "deep"  # the [[agent]] each role it runs is started as
```

When no folder on that machine is free, the issue stays ready, even while a folder on
another machine is free, and its author starts when a folder on that machine is released.
`temet-work status` lists it as `rota#44 waiting for a work folder on mac`. A `machine`
without `.author` moves every role: a refiner, reviewer, arbiter or investigator runs on the
machine it names, in the daemon's folder for its project, and never waits for a folder.

## Keeping a disk from filling

Authors' worktrees and build folders, and readers' checkouts, can fill the disk that holds a
machine's work folders. Two limits hold work back before it is full. Below `disk_free_min` the
machine takes no new work and goes on with the issues that already have a worktree there,
since their merges are what frees the space. Below `disk_free_stop` those wait too:

```toml
# ~/.config/temet-work/config.toml
[[project]]
id = "rota"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/rota"  # the code host and its name for the repository, as host:owner/name
path = "/home/vimes/src/rota"  # the person's own checkout of the repository on this machine
authors = 2  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[machine]]
id = "local"  # a machine: local for this one, or the machine of a [[project.checkout]]
disk_free_min = 50  # gigabytes that must stay free on the disk of its work folders; below it only issues with a worktree there go on; no limit when left out
disk_free_stop = 20  # gigabytes below which nothing starts there but a low_disk command; at most disk_free_min, and 20 or disk_free_min, the smaller, when left out
```

Once a minute the daemon reads the free space on each machine that has a work folder and on
its own, with or without a limit, through herdr-core's `machine.exec` there: `df` on each
work folder of that machine and on the daemon's worktrees and readers' folders. The smallest
figure counts, since any of those disks filling stops work. A machine whose limit changes is
read at once. A read that fails, as on a machine that cannot be reached, keeps the last
figure, and a machine not read yet is not held.

Without a `disk_free_stop` it is 20 GB, or `disk_free_min` when that is smaller, and then the
machine has the one limit. A `disk_free_stop` above `disk_free_min`, or without one, is refused.

| What would start on the machine | Below `disk_free_min` | Below `disk_free_stop` |
|---|---|---|
| A reviewer, an arbiter, or an author's next round, of an issue with a worktree there | starts | waits |
| A stage command, a bug test, the work before a review or a merge check of such an issue | starts | waits |
| A refiner, or an issue's first author | waits | waits |
| The preparation of a work folder, which fetches and runs the project's `setup` | waits | waits |
| An agent or a command of an issue whose worktree is on another machine, or that has none yet | waits | waits |
| An investigator, an analyst, a warm session, a discussion of a closed issue or an eval case | waits | waits |
| A command after the merge, whose issue has given its worktree back | waits | waits |
| A schedule's session | waits | waits |
| A schedule's command | waits, unless `low_disk` starts it | waits, unless `low_disk` starts it |

An issue has a worktree on a machine once its work folder there is ready and an author of it
has started there. The merge itself runs on the code host and never waits for a disk. The
agents already running on a machine go on below either limit: an author there still hears its
fixes and a reviewer its next round. An issue is still taken for refining and given a folder as
ever, and its agent starts once the machine has room.

One issue at a time has a repository's merge turn. When the merge check runs on another machine
than the issue's worktree, it waits while that machine is short, keeps the turn, and holds the
repository's other merges back until there is room.

Problems lists the machine with the limit it is below and the issues that wait for it, the
first ten by name: `disk on local: 40.0 GB free on the disk of its work folders, below its
disk_free_min of 50 GB; only issues with a worktree there go on; waiting: rota#14, rota#15`,
with `, read N minutes ago` once the reading is more than five minutes old. An issue's own
waits name the limit too.

The line goes, and what waited starts, once a reading is back at or above the limit. `temet-work
status` lists each machine under Machines with its free space and its limits, and the app
shows the limit, what still starts and the waiting issues on the machine's row:

```text
Machines
  local  40.0 GB free, disk_free_min 50 GB, disk_free_stop 20 GB; below disk_free_min, only issues with a worktree there go on; waiting: rota#14, rota#15
  mac  41.2 GB free, no limit
```

## Health readings and their budgets

The daemon counts what it is asked and what it does over a sliding window, each against a
budget. A reading over its budget lists a problem, keyed `health: ` and what it counts and
where from (`health: record writes summary/issues/276 of ankh`). The problem shows where every
problem shows (`temet-work status`, the app, the status page), is posted once to the projects'
`notify` webhooks ("Notices to a webhook"), and writes one warning line to the daemon's log
with the numbers when it opens, and one when it clears. Its line keeps the numbers from when
it opened, so a problem that stays over budget changes nothing more; it clears once its reading
is back within the budget and it has been open at least 10 minutes. The daemon works the
problems out at most once a minute, and at once after a client reports one. `temet-work health` prints
every reading against its budget.

| Reading | Window | Default budget | `[health]` key |
|---|---|---|---|
| Requests that change something, of one kind for one project | an hour | 600 | `requests_per_hour` |
| Refused requests of one kind for one project | an hour | 30 | `refused_per_hour` |
| Writes of one record | an hour | 60 | `record_writes_per_hour` |
| Writes of one record that left its body as it was | an hour | 10 | `unchanged_writes_per_hour` |
| New holders of one lease | an hour | 30 | `lease_takes_per_hour` |
| Share of the time the loop was busy | 10 minutes | 20 percent | `loop_busy_percent` |
| Share of the time the loop spent building views | 10 minutes | 5 percent | `view_percent` |
| Views built | 10 minutes | 600 | `views_per_10_minutes` |
| Starts of the daemon since the last install, from its start records | the 10 minutes before this start | 5, as the systemd unit's `StartLimitBurst` | none |

Reads are not counted as requests; the views built count what reading the view costs. The
restart problem clears 10 minutes after the daemon's start. A lease that lapses, because its
holder stopped renewing it without giving it back, is a problem until it is taken again or for
an hour, whichever comes first. A client that measures something of its own, such as TemeT's
driver counting its git processes, reports it with `report_problem`: the daemon lists it under
`client: PROJECT KEY` until the client clears it, or for 30 minutes after it was last reported.

```toml
[health]
record_writes_per_hour = 120
loop_busy_percent = 30
```

## Session and command slots

Suppose two projects share a machine. A refiner for one and an author for the other
can fill its two sessions. A reviewer then waits. One command can still run.

```toml
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"

[project.settings]
worktree_cap = 1

[[project]]
id = "watch"
repo = "github:ankh-morpork/watch"
path = "/home/vimes/src/watch"

[[project.checkout]]
machine = "pseudopolis"
path = "/srv/watch"
authors = 2

[[machine]]
id = "pseudopolis"
sessions = 2
commands = 1
accept = ["rota", "watch"]
disk_free_min = 50
disk_free_stop = 15

[[machine.checkout]]
project = "rota"
folders_in = "/srv"
authors = 2
```

The two checkout forms work alike. Use `path` for an existing checkout or `folders_in`
for a parent directory where the daemon can clone it. A local checkout can also go
under `[[machine]]` with `id = "local"`. Leave the checkout fields off its project then.

Each limit is a positive whole number. Omit a limit to leave that resource unlimited.
The daemon reads `slots = 3` as `sessions = 3`. Giving both names is an error. Omit
`accept` to take every project or give `accept = []` to take none. The two disk
limits, in decimal gigabytes, hold sessions and project commands back as "Keeping a
disk from filling" says. A command triggered by `low_disk` can still run to report or
resolve the problem. It takes a command slot like any other scheduled command.

Every live agent uses a session, including a group investigator, an analyst and a
resumed agent. An idle agent counts until its terminal ends. When the only session
is in use the daemon can stop an idle automatic author to admit the reviewer, and
later the reviewer to let the author fix the change. Under Waiting, an issue names
the machine and the holders. Machines shows both counts and the accepted projects.

Run stages, checks, setup commands, bug tests, cases, schedules and after-merge commands
share the command limit. A command keeps its place until the runner answers.
Reading a disk or checking a sign-in takes no place.

`worktree_cap` counts issues holding a worktree of that repository across machines.
The issue keeps its place through review until it releases the folder. A change to
several repositories needs room in each. Main checkouts, clones and shared readers'
folders use no place. Omit the setting to let the available folders decide.

Save the file or use a command. Each command reads the machine's version first.
A stale edit leaves the file untouched. Reducing a limit leaves running work alone.

```sh
temet-work machine set pseudopolis sessions 4
temet-work machine set pseudopolis commands 1
temet-work machine set pseudopolis accept rota,watch
temet-work machine set pseudopolis disk_free_min 50
temet-work machine set pseudopolis disk_free_stop 15
temet-work machine set pseudopolis runtimes claude,codex
temet-work machine set pseudopolis checkout.rota.authors 3
temet-work machine set pseudopolis checkout.watch.path /srv/watch
temet-work machine set pseudopolis accept unset
```

Use `unset` to remove a limit, accept all projects or allow every runtime. To refuse all projects pass
`'[]'`. A checkout edit takes `path`, `folders_in` or `authors`.

A stage that names plugins waits until the sign-in probe for its runtime and account
on the chosen machine lists each one. This also applies to the default account.
A reply from an older runtime that omits the list works for stages with no required
plugins. The daemon checks again every ten minutes.

## Agents in tmux

Agents run in herdr-core terminals unless the `runner` setting names another runner. With
`runner = "tmux"` they run in tmux sessions on the daemon's own machine instead. It is read
at every level of the settings chain, as `docs/settings.md` says, so it can move every agent,
one project's, one milestone's, or, set by a person with `temet-work set rota#12 runner tmux`,
one issue's:

```toml
# ~/.config/temet-work/config.toml
[settings]
runner = "tmux"  # where an agent's terminal runs, by the runner's id in this build
```

The daemon runs its agents on a tmux server of its own, `tmux -L temet-work-XXXXXXXX -f
/dev/null`, where the eight hex digits are a hash of the event log's path, so a second daemon
started with its own `--log` has a server of its own, and the same daemon started again finds
its sessions again. `-f /dev/null` keeps the server from reading your `~/.tmux.conf`, so a
session attached to it shows tmux's defaults. Each session is named for its agent and a
number, such as `author-3-1733170000001`. To watch one, list the server's sessions and
attach:

```sh
ls ${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/       # the daemon's socket is the temet-work-… one
tmux -L temet-work-XXXXXXXX ls
tmux -L temet-work-XXXXXXXX attach -t author-3-1733170000001
```

tmux runs agents on this machine only. An agent that the `machine` setting sends to another
machine fails to start, with a line under Problems saying it needs a runner that reaches that
machine, such as herdr.

tmux does not report whether a program is working, so the runner reads each session's screen
once a second. A turn shows Claude Code's or Codex's "esc to interrupt"; a prompt shows its
question, such as "Do you want to proceed?"; between turns the input line shows. A screen
with none of these is unknown: the agent's state shows `unknown` in `temet-work status` and the
desktop app, never working, and nothing is typed into it, since it may be a prompt the runner
does not know. An unknown agent is neither reminded nor stopped, and after three times
`remind_after` (thirty minutes by default) it is listed under Problems with the command that
shows its screen. The same holds for a herdr agent that was working when herdr-core restarted,
until herdr-core reports its state again. tmux cannot tell a program lost to a signal or a
reboot from one that ended, so an agent whose session is gone has ended, and a usage-limit
error is not read from a tmux screen.

The program and its environment, the agent's secret among them, reach the session through a
script of mode 0600 in `tmux/` beside the event log, which the session's `sh` removes as it
reads it. No tmux command line holds them.

Under systemd, a tmux server the daemon started is in the daemon's control group, and
`systemctl --user restart temet-workd` ends it with every agent in it. To keep the agents
across a restart, start the server from a unit of its own before the daemon, so it lives in
that unit's control group and the daemon's sessions are made on it:

```ini
# ~/.config/systemd/user/temet-work-tmux.service
[Unit]
Description=The tmux server temet-workd runs its agents on
Before=temet-workd.service

[Service]
Type=forking
# The socket name the daemon uses: temet-work-XXXXXXXX from `tmux ls` above.
ExecStart=/usr/bin/tmux -L temet-work-XXXXXXXX -f /dev/null new-session -d -s keep
ExecStop=/usr/bin/tmux -L temet-work-XXXXXXXX kill-server

[Install]
WantedBy=default.target
```

The `keep` session holds the server open while no agent runs; the daemon reads only the
sessions it started.

## Runtimes, runners and trackers from outside the repository

A runtime, a runner or a tracker that is not built into temet-work can be a program of your
own, named in the machine file as an `[[extension]]`. A runtime's or a runner's id becomes a
value of the `runtime` setting (for an `[[agent]]`) or the `runner` setting, beside the ones
the build has:

```toml
# ~/.config/temet-work/config.toml
[[extension]]
family = "runtime"  # runtime, runner or tracker: the setting whose value its id becomes, or the tracker a project or area names
id = "nobby"  # a short name, a value of the runtime or runner setting or a tracker's id; not the id of one of this build's own runtimes, runners or trackers
command = ["/home/vimes/bin/nobby"]  # the program and its arguments, started when the daemon starts and spoken to in JSON-RPC lines on its standard input and output

[[agent]]
id = "constable"  # a short name the groups' roles use
runtime = "nobby"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "hex"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "high"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)
```

The daemon starts each extension once, when it starts, and asks it what it is (the
`discover` call in `docs/extensions.md`, "The subprocess bridge"). An extension that cannot
be started, that says it is of the other family, or that speaks a major version of its
family's contract this build does not speak stops the daemon's start with one line naming
it and both versions, such as `extension nobby speaks harness/2.0; this build speaks
harness/1`. An id that is one of the build's own runtimes, for a runtime extension, or one
of its own runners, for a runner extension (`claude`, `herdr`), also stops the start, with
`[[extension]] ID: ID is a FAMILY of this build's own; give the extension another id. This
build has: ...`. `temet-work check` starts the extensions too and prints the same lines. Extensions are read only at a start: a save that changes `[[extension]]` prints
`extension changed in PATH; it applies when the daemon starts again`, and an `[[agent]]` that
names an extension the daemon did not start is refused, naming the runtimes it has.

The program runs as you, in your home folder, with only `PATH`, `HOME`, `LANG`, `TMPDIR`
and `XDG_RUNTIME_DIR` from the daemon's environment. Its standard error goes to the
daemon's. A runtime extension is asked for each agent's program away from the daemon's
loop, so a slow one delays only that agent's start; one that fails or does not answer
within 10 seconds lists the reason under Problems, and the next round asks again. A
program that exits is started again at the next call.

A runner extension's terminals are its own. When its program exits while the daemon runs,
each terminal it had started and not ended is reported lost, and its agent carries on as
after any lost terminal; the runner part starts the program again when it follows the runner
again, waiting longer after each try that fails. When the daemon starts again, the new program's first full list
lacks the terminals the old one held, unless the extension keeps them outside its own
process as herdr-core does; their agents then end, and count as started.

A tracker's id is a tracker a project's own file names with `[project] tracker`, or an
`[[area]]` with `tracker`, as it would name `jira`. Its token, such as an API token for the
service it reads, is named with `secret`, as `env:NAME` or `file:PATH`, never written in the
file:

```toml
# ~/.config/temet-work/config.toml
[[extension]]
family = "tracker"  # runtime, runner or tracker: the setting whose value its id becomes, or the tracker a project or area names
id = "clacks"  # a short name, a value of the runtime or runner setting or a tracker's id; not the id of one of this build's own runtimes, runners or trackers
command = ["/home/vimes/bin/clacks"]  # the program and its arguments, started when the daemon starts and spoken to in JSON-RPC lines on its standard input and output
secret = "file:/home/vimes/.config/temet-work/clacks-token"  # for a tracker: env:NAME or file:PATH, the variable or the file only you may read that holds its token; sent with each call, never in its environment
```

```toml
# .temet-work/config.toml
[project]
tracker = "clacks"  # the tracker that holds its issues, by its id in this build; the code host's own tracker when left out
tracker_project = "night-watch"  # the tracker's name for the project, such as a project key; the repository's name when left out
```

The daemon reads the token at each call, from its own environment or from the file, which
only you may read or change (`chmod 600`); a new token needs no restart. It sends the token in
that call's `_meta.secret` alone: the program's environment does not hold it, and no agent's
does. `secret` is refused on a runtime or a runner, and a literal token is refused, without
being repeated. A token that cannot be read fails the call as refused access, with a problem
naming the reference, never the token. Wherever the program's answer or error holds the
token, the daemon puts `[secret]` in its place, so it reaches no issue title, event, problem
or notice. A tracker extension whose id is one of the build's own trackers (`github`, `jira`,
`gitlab`) stops the start with `[[extension]] ID: ID is a tracker of this build's own; ...`.

The tracker part asks for a project's addresses on the daemon's loop, which never waits on a
program. The first read of a project's issues or milestones also asks the program for both
addresses, away from the loop, and they are kept; until then the project's issues have no
address in `temet-work status` and the desktop app. A call that finds no answer within 10
seconds fails, is listed under Problems as any tracker's failed sync is, and is tried again at
the next sync.

### An extension with a manifest

An extension that has a `temet-ext.toml` beside its program says there what it runs and what it
needs. `temet-work ext install PATH` shows that and writes this entry once you agree
(`docs/commands.md`). `manifest` takes the place of `command` and `secret`:

```toml
# ~/.config/temet-work/config.toml
[[extension]]
family = "tracker"  # runtime, runner or tracker: the setting whose value its id becomes, or the tracker a project or area names
id = "clacks"  # a short name, a value of the runtime or runner setting or a tracker's id; not the id of one of this build's own runtimes, runners or trackers
manifest = "/home/vimes/clacks/temet-ext.toml"  # its temet-ext.toml, which says what it is, what it runs and what it asks for; in place of command and secret
acts = ["tracker.comment", "tracker.close"]  # its calls a read-only run may not make, beside those its manifest lists

[extension.grants]
net = ["clacks.invalid"]  # the hosts it says it reaches; with none, Linux 6.7 refuses it TCP; which host is not enforced
commands = [["git", "fetch", "*"]]  # the programs it may start, each with its arguments; held to the programs under Landlock, and the arguments are not enforced
read = ["./watch.json"]  # what it may read, held to under Landlock
write = ["~/.local/state/clacks"]  # what it may read and change, held to under Landlock
env = ["CLACKS_REGION"]  # the daemon's variables it gets, beside a fixed PATH and LANG
secrets = { CLACKS_TOKEN = "file:/home/vimes/.clacks-token" }  # where each secret it is sent is, env:NAME or file:PATH, by the name its manifest gives it; sent with each call, never in its environment
```

What is not under `[extension.grants]` is not granted, so an extension whose manifest later asks
for more gets no more until you add it. Remove an item to take it away, or narrow it: a folder
to one under it, `*.clacks.invalid` to one host, `*` in a command to the argument it stands for.
An item the manifest does not ask for stops the daemon's start, naming it, and so does a granted
path or program that is not there. `acts` can add calls to those the manifest lists and cannot
remove one. `docs/extensions.md` has the rules of each ("Manifests and grants") and says what the
system holds the program to ("Confinement on Linux"). On macOS nothing holds it to its paths,
programs or hosts: it runs as you.

The daemon writes a line such as `extension clacks: Landlock holds it to the granted paths and
programs, ...` or `extension clacks: not confined: macOS has no Landlock. ...` on its standard
error when it starts the program. An extension with `command` runs as described above, with no
grants and no confinement on any system.

### Checking an extension

Before naming an extension here, check it with `temet-work ext test PROGRAM [ARG...]`
(`docs/commands.md`), which runs its family's contract checks through the same bridge with no
daemon; a tracker takes `--project NAME` first. `tests/ext/runtime/nobby`,
`tests/ext/runner/colon` and `tests/ext/tracker/clacks` in this repository are small
examples of each family, in Python.

## The database

Run `temet-work database start` with Bash, OpenSSL and a running Docker or Podman engine, or `temet-work database use "$DATABASE_URL"` with the URL of an existing PostgreSQL database. Check the saved address with `temet-work database status`. See [Set it up](user-guide/setup.md) for the installation steps.

At startup and for each database command, `temet-workd` takes the first setting present in this order.

1. `--database env:NAME` or `--database file:PATH`.
2. `TEMET_WORK_DATABASE` holding the URL.
3. `[store] database` in the machine file, for example `database = "env:WATCH_DATABASE"` under `[store]`.
4. For the default machine file only, `$XDG_CONFIG_HOME/temet-work/database` (default `~/.config/temet-work/database`).

A bad setting fails the command. An alternative `--config FILE` skips the last step. A reference reads the URL from the named variable or file. Keep address files private (mode 0600). Restart the daemon to change databases.

With a database selected and no machine file, the daemon loads projects, groups and agents from the database and writes the machine file. Settings, accounts, machines and variants stay in the database. The daemon reads `listen`, `web`, extensions and `daemon_host` from the file at startup. The machine's name in the database comes from `daemon_host`, else the host name, at the first start. Running `temet-workd migrate` alone creates no machine file.

Three commands of `temet-workd` work on the database and exit. Each takes the same `--config`
as the daemon:

| Command | What it does |
|---|---|
| `temet-workd migrate` | Applies each migration this build has that the database lacks, and names each. A daemon applies them too as it starts, under the same lock, so a new build never stops on a migration nobody ran; it does not start when one was changed after it was applied or sorts before one already applied, and names it. |
| `temet-workd import FILE` | Moves the event log at `FILE` into the database in one transaction, and says how many events, issues, open issues, agents and projects it holds. The database must hold no event yet. A log is read whole, as it is when the command starts, so stop the daemon that writes it first. |
| `temet-workd verify` | Replays every event the database holds and compares the result with the objects the database holds, then says how many events it read and whether the two agree. It exits 1 when they differ, naming each object. What the daily deletions removed is counted apart and is not a difference. Neither is a review round stored without the commits it judged, as older builds wrote it, when the rest of the round agrees. Several daemons can share a database. The count of events and the time of the last one then stay where the daemon with the global claim left them while only other daemons commit. `verify` names the two as behind and still agrees. That daemon corrects them at its next commit or start. Once the daily deletions have removed events, `verify` reports such a lag as a difference until then. It lists each done issue whose events are gone. It also exits 1 when events are gone that the daily deletions do not explain, and when it meets an event this build cannot read. |

`temet-work status` ends with what the daemon sees of its database: the round trip of one
statement, and the ten statements that took most time over the last hour, each with its calls
and its time.

Two global settings say how long the database keeps what it may let go: `keep_agent_changes`,
the days an agent's state changes are kept once its issue is done, and `keep_writes`, the
days a write an outside client asked for is kept once it finished. Both are 30 unless set
(`docs/settings.md`). The daemon deletes what is older once a day.

### Moving a daemon from its event log to the database

A daemon that kept its state in `events.jsonl` moves to the database once, with the daemon
stopped, since events written after `import` reads the log would not be moved. With the
service and the paths of "Starting the daemon when anything asks", below, and a server named
`temet-work-pg` on port 5432:

```sh
temet-work database start
temet-work database status
```

Check that the selected database is the intended empty destination and that no override points elsewhere before importing.

```sh
systemctl --user stop temet-workd.socket temet-workd.service
temet-workd migrate
temet-workd import ~/.local/state/temet-work/events.jsonl
temet-workd verify
systemctl --user start temet-workd.socket temet-workd.service
```

Keep `events.jsonl` until `verify` agrees.

### A database on another machine

A daemon connects to a database at a network address over TLS when the address asks for it.
Put the whole address in the owner-only file or the variable `[store] database` names:

```text
postgres://temet_work:PASSWORD@db.invalid:5432/temet_work?sslmode=verify-full&sslrootcert=/home/vimes/.config/temet-work/db-ca.pem
```

With `sslmode=verify-full` the daemon checks that the server's certificate is signed by a
certificate in `sslrootcert` and names the host in the address, and refuses to connect
otherwise. Leave `sslrootcert` out for a certificate a public authority signed. Every build
has TLS, so a release archive and `scripts/install-daemon` need no extra feature.

### More than one daemon on one database

Run one daemon on each machine, all on one database, and every machine shows all the work
and does the part it can do. Each daemon has its own machine file, whose `[store] database`
names the same database, and that file lists what is on its own machine: its projects, its
checkouts with their `authors`, its `sessions` and its groups.

The file on `ankh`, which works on `watch`:

```toml
[[machine]]
id = "local"
sessions = 6

[[project]]
id = "watch"
repo = "github:ankh-morpork/watch"
path = "/home/vimes/src/watch"
authors = 4
```

The file on `quirm`, which works on `post`:

```toml
[[machine]]
id = "local"
sessions = 3

[[project]]
id = "post"
repo = "github:ankh-morpork/post"
path = "/home/moist/src/post"
authors = 2
```

Each file also has its own `[[agent]]` and `[[group]]` entries.

The world is what all the files list together. A save, a start or a stop of one daemon adds,
changes and removes only what its own file lists. The start order does not matter once every
machine's daemon has started on a build with this rule.

Each machine has a name in the database, and its folders, agents, limits, accounts and disk
readings carry it. The daemon takes the name from `daemon_host`, else from the machine's host
name, when it first starts, and keeps it in `machine` beside its log
(`~/.local/state/temet-work/machine`). `local` in a machine file always means the machine that
file is on. A `daemon_host` changed later changes the address agents on other machines use and
leaves the name as it is. Two machines must not have one name: each would take the other's
claims, so never copy the `machine` file to another machine.

One project may be in two files, each with its own checkout. The second machine's folders are
then called `watch@quirm/1`. A group or an area with one id in two files gets the projects,
areas and milestones of both, and a group that names no milestone in one of them takes every
issue. Its `refining_at_once` counts each machine's issues apart. For anything else that two
files give differently, such as a group's agent, a setting or an account's folder, the
machine listed first is followed. The other daemon says what differs under Problems as
`machine file`. Routes and a machine's `runtimes` are the exception: each start follows the
file of the daemon that looks after its machine ([Routes](#routes)).

A daemon claims an issue when its own machine has a checkout of every repository the issue
changes and a group in its own file covers the issue. Issues that more than one machine can
work are divided evenly between their running daemons, and stay on the machine of the daemon
that claimed them: its groups run them, in its folders. A `machine` setting that names a
machine keeps the issue to that machine's daemon, and `local` means the machine the issue is
worked from. An issue whose work folder is on a machine waits for that machine's daemon, also
while it is stopped. When a file stops covering an issue, its daemon finishes what has a work
folder or a running agent there and gives the rest back, and another daemon that can work it
takes it over 30 s later.

A daemon runs programs and reads disks, terminals and sessions only on its own machine and on
the machines its own file has a checkout on. A command whose `on`, or a role whose `machine`
setting, names any other machine does not run, and Problems says so. List a checkout over SSH
in one machine's file only, and never on a machine that runs a daemon of its own, which lists
its own checkouts.

Only the daemon holding a project's claim reads its tracker, and the others hear what it
read. Its agents' ids carry the machine's name (`author-ankh-3`). A command about an issue
another daemon works, or a `set`, `hold` or `resume` on a daemon that does not hold the global
claim, is refused with the other daemon's name, so send it to that daemon's socket. A change
to projects, groups, agents or a machine edits the file of the daemon it is sent to.

One daemon holds the global claim and does these for all of them:

- It starts investigations and analyses, for the groups in its own file only. A group that is
  in no other file than another machine's gets none while this daemon holds the claim.
- It applies `temet-work tidy`, on its own machines only, so a daemon without the claim can
  preview a cleanup and not apply one.

A schedule runs on a machine of the daemon that holds its project.

To move daemons that already share a database to a build with these rules, stop all of them.
Start first the one whose machine has the folders the database calls `local`: the first daemon
with the global claim gives that `local` its own machine's name, with the same folders, issues
and agents. Then start the others. An older build cannot read what a newer one writes, so do
not run both on one database.

To retire a machine, first take its projects, groups and machines out of its file and let its
daemon run until its issues are finished and its folders are gone, then stop it. What a
stopped daemon's file last listed stays listed. To give a machine another name, retire it in
the same way, write the new name in its `machine` file, and put its projects back.

A daemon renews its claims every 30 s, each for 60 s. One whose claims have not been
renewed for 45 s stops starting and merging, says why under Problems, and goes on after its
next renewal. When a daemon stops, its claims lapse within 60 s, and another takes them over
once it has seen them lapsed for 30 s and starts its own agents on their issues.
The daemon that lost a claim stops the agents it ran on that issue as soon as it learns the
claim moved: from a commit the store refused, from a renewal that no longer holds it, or, if
it was not running, when it starts again. Until then its agents run beside the new holder's,
and their commands to it are refused with the new holder's name. A daemon that meets an event a newer build wrote stops the work of
that event's project and says so under Problems until it is upgraded.

## Running the daemon

`temet-workd` works in batches: it takes in whatever has come (a request, an agent's new
state from herdr-core, a part's finished work, a time a part asked to be called at), applies
it, commits it to the database once, and only then answers and starts the batch's work
(`docs/architecture.md`, "The event loop"). With nothing coming in and nothing due it waits;
it runs nothing on a fixed clock. It prints each new problem to stderr. `--once` asks each
part once what is due, runs that work to its end, and prints the state as text. `--hold`
starts the daemon held, as `temet-work hold` holds it (`docs/commands.md`, "Holding the
daemon"): the hold is logged before the configuration is applied and before the first batch,
so the daemon comes back without starting anything, and `temet-work resume` lifts it. A
database that is held already stays held, with or without the flag.

The daemon reaches herdr-core at `HC_TERMINAL_SOCKET`, else at
`$XDG_RUNTIME_DIR/herdr-core/default.sock`.

When it starts, the daemon makes the person-token file,
`$XDG_CONFIG_HOME/temet-work/person-token` or `~/.config/temet-work/person-token`, when it is
missing, and says so on stderr; it never replaces one. A command that changes something and
names no agent needs the token in it (`docs/commands.md`, "How the daemon knows who sent a
command"). A file that is empty or that others than its user can read or change does not stop
the daemon: it lists `person-token` under Problems with the reason, refuses a person's
commands until the file is fixed (`chmod 600 FILE`, or `temet-work token --person --new`),
and clears the problem at the first command that carries the right token. A second daemon,
for a test or a real run from a branch, is started with its own `XDG_CONFIG_HOME` as well as
its own `--config`, `--log` and `TEMET_WORK_SOCKET`, so that it makes and reads a file of its
own and never the person's.

### Starting the daemon when anything asks

Under systemd, a socket unit lets anything that talks to the daemon start it: `temet-work`,
the desktop app and an agent's MCP calls. systemd holds the socket, so the daemon can be
stopped, can crash or can be restarting, and the next request still finds the socket. If
no daemon is running, that request starts one. The request waits in the socket's queue
until the daemon has read its log, then gets its answer.

The units are in `scripts/systemd`: `temet-workd.socket`, `temet-workd.service`, the drop-in
`temet-workd.service.d/limits.conf` and `temet-workd-failed.service`. `scripts/install-daemon`
installs them in `~/.config/systemd/user` and enables the socket and the service. It always
writes the drop-in and the failure unit, keeping a file it replaces as `NAME.bak`. It writes
`temet-workd.service` and `temet-workd.socket` only when the machine has none, and never
replaces one that is there, because a machine's own service unit carries what the shipped one
does not: its `PATH` and proxy variables, a working folder, or an `ExecStart` that wraps the
daemon to hand it a token. The script prints each file it wrote and each it kept.
`scripts/install-daemon PREFIX` installs the programs in `PREFIX/bin` and writes that folder
in place of `~/.local/bin` into the units it writes.

The restart rules are all in the drop-in, so they apply to the machine's own service unit too.
The service restarts the daemon when it stops, after 5 s and then after a longer wait each
time, up to 2 minutes (`RestartSec`, `RestartSteps`, `RestartMaxDelaySec`). With
`RestartMode=direct` a start that fails and is tried again does not run `OnFailure`. After 5
starts in 10 minutes (`StartLimitBurst`, `StartLimitIntervalSec`) systemd stops starting it,
the unit shows in `systemctl --user --failed`, and `OnFailure` runs
`temet-workd-failed.service`. That runs `temet-work daemon-failed`, which posts one message to
each distinct `notify` address the machine file's projects name ("Notices to a webhook"),
saying the daemon stopped, how often it started and why its last start failed.

Each start and each failed start is a line in `starts`, beside the event log
(`~/.local/state/temet-work/starts`). `temet-work health` reads it and exits 1 when the daemon
started 5 times in the last 10 minutes, the same number at which systemd stops it, and names
why the last start failed. It counts only the starts after the last install:
`scripts/install-daemon` adds an `installed` line and runs `systemctl --user reset-failed`, which
restarts systemd's own count too, so the install's restart is the first start of both counts.

`scripts/install-daemon` builds and installs `temet-work` and `temet-workd`, applies the
migrations, installs the units, restarts the service, and waits up to a minute for
`temet-work health` to pass. It exits 1 with the service's last log lines when the daemon is not
up and healthy by then. A migrate, the daemon's own at its start included, waits at most 60 s
for another process that holds the migrations lock, then stops and says so.

`systemctl --user enable --now temet-workd.socket temet-workd.service` turns both on. The
service stays enabled so the daemon's rounds run from login, not only after the first
request. `%t/temet-work/daemon.sock` is where `temet-work` looks when `TEMET_WORK_SOCKET`
is unset. The daemon's first line says whether it took the socket from systemd, and names
both paths when the socket is not where `temet-work` looks.

A daemon built before it could take the socket from systemd finds the socket already
answering and exits, so install the new build before you enable the socket unit. A new
build runs once the daemon restarts: `systemctl --user restart temet-workd.service` after
the install, and the daemon comes back as it was, held or not. To pause the
work, use `temet-work hold`, not `systemctl stop`: the next request starts the daemon
again, and it comes back held. `temet-work` waits 60 s for an answer, so a daemon that
cannot start gives an error, not a command that never returns.

## The desktop app

`scripts/install-app` builds the desktop app in release and installs `temet-work-app` beside
the daemon, with its launcher entry, `temet-work.desktop`. A window already open watches the
installed file and, when it changes and the build is not its own, says a restart picks it up.
`temet-work-app --version` and `--build` print its version and build. Its Add project action
asks the questions `temet-work add` asks ("Adding a project", above).

## In the code

- `KEYS` in `crates/model/src/files.rs` holds every key of both files with its comment, and
  the setting each gives a value to. `temet-work add`, the desktop app and these docs take
  each comment from it.
- `files::parse_project` reads the project file, and `config::Config::parse` the machine
  file.
- `tests/configuration/own_files.rs` reads each TOML example in this document whose first line names its
  file, and fails when one does not load or a key's comment differs from `KEYS`.

## Decided, open to change

These choices were made with the two files, in
[temet-work#271](https://github.com/temet-ai/temet-work/issues/271). The numbers are the
decisions recorded on that issue.

- Two files: what is true of the project in its repository, what is true of one machine on
  that machine.
- temet-work reads CI results. Commands after a merge use `run` stages in `.temet/flow.toml`;
  the old `deploy`, `verify` and `run_in` settings remain removed.
- `ready` refuses an agent's pull request that changes `.temet-work/` (decision 121), so only
  a person changes `ci`, `merged_by` or a brief's text.
- A checkout on another machine is listed under its project as `[[project.checkout]]`
  (decision 122).
- A machine file in the old shape stops the start, naming each old key and its replacement
  (decision 123).
- Effort reaches Claude Code as `--effort`, Codex as `-c model_reasoning_effort` and opencode
  as the model's variant (decision 124).
- Runtime, model and effort come only from the machine file's agents, and for one issue from
  a person or a plan (decision 125).
- Worktrees live in `worktrees/<project>/<n>` beside the event log (decision 126). Worktrees
  of the person's checkout replace clones made by hand; they share one `.git`, and
  temet-work makes and removes them.
- A group does only the stages in its `does`, and a group without `does` is refused
  (decision 127).
- Research is the investigator's work, which files issues; a group that writes findings
  instead would need a new role.
