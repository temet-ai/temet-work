---
session_id:
  - 7bb2fb4e-ea63-41fd-bb34-aad02f0a2882
  - 3f18e0c3-9e38-42e7-8d05-5740c115b38d
  - 48c80237-558e-4a4a-a82d-bd96b37f1f46
  - 198d20e8-7c5c-4a63-b1e6-5f43be8c6607
  - 3ee4a4e0-4c22-4ed9-ad8f-7d0dd362241c
  - eb217f0e-246e-4b24-827a-85da18bcc2dc
---

# Configuring temet-workd

`temet-workd` reads one TOML file at start, and again each time it is saved. It lists the
projects whose issues it works on, the work folders agents use, and the groups of agents.

| What | Where |
|---|---|
| Configuration | `$XDG_CONFIG_HOME/temet-work/config.toml` (`~/.config/temet-work/config.toml`), or `--config FILE` |
| Event log | `$XDG_STATE_HOME/temet-work/events.jsonl` (`~/.local/state/temet-work/events.jsonl`), or `--log FILE` |

The daemon works in batches: it takes in whatever has come (a request, an agent's new state
from herdr-core, a part's finished work, a time a part asked to be called at), applies it, syncs
the event log once, and only then answers and starts the batch's work (`docs/architecture.md`,
"The event loop"). With nothing coming in and nothing due it waits; it runs nothing on a fixed
clock. It prints each new problem to stderr. `--once` asks each part once what is due, runs that
work to its end, and prints the state as text. `--hold` starts
the daemon held, as `temet-work hold` holds it (`docs/commands.md`, "Holding the daemon"):
the hold is logged before the configuration is applied and before the first batch, so the
daemon comes back without starting anything, and `temet-work resume` lifts it. A log that
is held already stays held, with or without the flag.

## Jira

A project whose issues are in Jira Cloud names the tracker `jira` and its project key:

```toml
[[project]]
id = "eng"
tracker = "jira"
name = "ENG"              # the Jira project key
repo = "temet-ai/eng"     # Jira holds no code: name the code host's repository
code_host = "github"
```

An area can name a Jira project the same way with `tracker = "jira"` and `tracker_project = "ENG"`.

The service calls the Jira Cloud REST API v3 with `curl`. The site and the sign-in come from
the daemon's environment, never from this file:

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

## GitLab code host

A project whose merge requests are on GitLab names the code host `gitlab`, whatever its tracker:

```toml
[[project]]
id = "rota"
tracker = "github"
name = "example-org/rota"
code_host = "gitlab"
repo = "example-group/sub/rota"   # the full group path, with every namespace
```

`repo` is the full path with its namespaces. The service runs `glab`, so `glab` must be
signed in (`glab auth login`) for the daemon's user, and no token goes in this file. It
reaches the host `glab` uses by default; for another one, set `GITLAB_HOST` for the daemon.
A pipeline reads as failed as soon as a job that may not fail has failed. A merge request is
merged at once, in the way the `merge` setting says (`squash`, `merge` or `rebase`), and
`glab` is not asked to remove its source branch. After one repository of an area's issue
merges, the next waits for the newest pipeline of that commit on the target branch; one held
at a manual job has not passed and is listed as a problem until someone runs the job.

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
   the events Issues, Milestones, Labels, Pull requests, Pull request reviews, Check runs,
   Check suites, Workflow runs, Statuses and Pushes. With the GitHub CLI:

   ```sh
   gh api -X POST repos/ankh-morpork/watch/hooks -f name=web -F active=true \
     -f 'config[url]=https://smee.io/AbCdEf123' -f 'config[content_type]=json' \
     -f "config[secret]=$(cat ~/.config/temet-work/webhook-secrets/ankh-morpork/watch)" \
     -f 'events[]=issues' -f 'events[]=milestone' -f 'events[]=label' \
     -f 'events[]=pull_request' -f 'events[]=pull_request_review' -f 'events[]=check_run' \
     -f 'events[]=check_suite' -f 'events[]=workflow_run' -f 'events[]=status' \
     -f 'events[]=push'
   ```

4. Set the project's `webhook_channel`, in the file or with `temet-work set watch
   webhook_channel https://smee.io/AbCdEf123`:

   ```toml
   [[project]]
   id = "watch"
   tracker = "github"
   name = "ankh-morpork/watch"
   [project.settings]
   webhook_channel = "https://smee.io/AbCdEf123"
   ```

`webhook_channel` is read for a project only, and only a person sets it. What each delivery
leads to:

| Delivery | Read |
|---|---|
| `issues`, `milestone`, `label` | one sync of the project's issues and milestones |
| `pull_request`, `pull_request_review`, `check_run`, `check_suite`, `workflow_run` | each pull request in review that it names, with its CI while its round's CI has not finished |
| `status`, and CI that names no pull request, as for a fork's | each of the repository's pull requests in review |
| `push` to the default branch | each of the repository's pull requests in review, which may now conflict: at once, and again `ci_every` later, since GitHub works the conflict out after the push and sends no delivery when it has; and the main pipeline an issue that merges waits on |
| `check_suite`, `check_run`, `workflow_run` or `status` on the default branch | the main pipeline an issue that merges waits on, which is not read on the timer while it runs and the channel is connected |

A delivery only says what to read. The read goes to GitHub's REST API as it does on the timer,
so nothing in a delivery's payload is stored or acted on. A delivery whose
`X-Hub-Signature-256` does not match the secret is dropped, logged on standard error and listed
under Problems until one that matches comes. When the secret file is missing, deliveries are
taken unsigned; a forged one then costs one conditional read.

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
So is one whose second read found none either, once its `ci` setting is set to false, as the
problem line asks: that read reports its checks as passed.

## Example

```toml
# A project: a repository and the tracker its issues come from.
[[project]]
id = "radar"              # short id, used in issue ids such as radar#44
tracker = "github"        # the tracker service
name = "temet-ai/radar"   # the tracker's name for it
# code_host = "github"    # where its pull requests are ("github" or "gitlab"); the tracker when left out
# repo = "temet-ai/radar" # the code host's name for it; name when left out
# ci = false              # its pull requests run no CI; the plan's checks are left to the reviewer

# Settings (docs/settings.md): [settings] is global, [settings.reviewer] is for one role,
# and takes only the settings that take a role (docs/settings.md, Roles).
# A model belongs to a runtime, so a `model` table names the runtime each one is for.
# [settings]
# runtime = "claude"
# [settings.model]
# claude = "sonnet"
# [settings.reviewer]
# runtime = "codex"
#
# A project's, an area's and a milestone's own: under the project, the area or [[milestone]].
# [project.settings.model]
# claude = "haiku"
#
# [[milestone]]
# of = "radar"                 # a project or an area
# name = "Slack sign-in rework"
# [milestone.settings.model]
# claude = "opus"

# A work folder: a checkout an author works in, one issue at a time.
[[folder]]
id = "radar-1"
project = "radar"
path = "/home/me/src/radar-1"
# machine = "local"       # the default

[[folder]]
id = "radar-2"
project = "radar"
path = "/home/me/src/radar-2"

# An area: projects that work together (docs/areas.md). When one tracker project
# serves all of them, the area names it and its projects name no tracker of their own.
# [[area]]
# id = "guild"
# name = "Thieves' Guild"
# projects = ["guild-ui", "guild-api"]
# tracker = "jira"
# tracker_project = "GLD"

# A group: agents working through some projects' issues.
[[group]]
id = "group-1"
name = "Group 1"
projects = ["radar"]
# areas = ["guild"]                        # whole areas: their own issues and their projects'
milestones = ["Slack sign-in rework"]   # first to last; leave out for every issue
refining_at_once = 1                    # the default
# queue_low = 4                         # starts an investigator below this many issues in its queue
# investigate_every = 120               # minutes from one investigation's end to the next; the default
```

A group takes its projects' open issues in milestone order, then in the tracker's order.
It refines `refining_at_once` issues at a time. It starts an author on a refined issue
when one of the project's folders is free (on the issue's `machine`, when that setting
names one) and every issue in the issue's "Depends on" lines is done. A project with two
folders has at most two authors working at once. A folder whose issue has merged or been
closed is not free while that issue's author still runs, as when its stop failed.

A merged pull request named in a "Depends on" line counts as done. In such a line, `#491` is
number 491 of the same project. An issue of another project or area has that project's or
area's id, or its tracker's name for it, before the number: `klatch#4` or `owner/repo#4`.
For a dependency the daemon has not synced, a sync asks the tracker of its project or area
whether it is closed. When no configured tracker can be asked about it, or the tracker answers
with an error, `temet-work status` lists the dependency under Problems with the reason, and
the issue waits. The dependency is also listed under Problems when the tracker says it is open
but a sync of its project or area, once one has worked, does not list it, as GitHub lists no
pull request among the issues. The daemon then never syncs it, and the issue waits on it.

An issue leaves a group's scope when the group no longer lists its milestone, project or
area, because the issue moved or the group changed. An agent already working on it
finishes its step: a refiner its plan, an author its change or the fixes it has heard, a
reviewer its round, an arbiter its ruling. After that the group does not start an agent on
it, send a fix or a new review round, or merge an approved change. The issue keeps its
work folders and its idle author, which hold its branch and what the author knew.
`temet-work status` and `temet-work issue` show its stage followed by "out of scope".
Three cases go differently:

- A refined issue no author has started on holds no agent or folder, so another group
  whose lists cover it takes it, without refining it again.
- A refining issue whose refiner stops before its plan is in goes back to the new issues.
  It holds no refining slot while it is out, and is refined from the start when a group
  takes it.
- An issue with one of its pull requests merged finishes: the rest merge in the plan's
  order, then it is done and closed in its tracker.

When the issue is back in its group's lists it carries on from the stage it reached: the
agent that stage needs starts or is told, or the merge goes ahead. An issue with a plan is
not refined again.

A group's work queue is the refining, ready and new issues in its scope (its milestones,
projects and areas): those it is refining or has refined and not started, and those no group
has taken yet. An issue moved out of them does not hold off an investigator, and counts again
once it is back. Refining and new issues count whatever they depend on. A ready issue counts
only while it would start once a work folder is free, even in a project with none yet, decided
by the same rule that starts its author: its group covers it and every issue in its "Depends
on" lines is done.
`temet-work status` lists each ready issue that would not start under Waiting, with a line for
each reason:

- `radar#44 waiting on radar#51, never synced`: the daemon holds no issue by that name, in the
  issue's own project or another, so nothing says it is done.
- `radar#44 waiting on radar#51, out of scope (Later is not a milestone of core)`: the
  dependency is open and in a milestone the group does not take, even when another group takes
  it. The brackets say `no group covers it` when no group covers the dependency at all. A
  dependency on a repository that no project or area matches is one no group covers: no tracker
  is asked about it, and the line shows it as the issue's text writes it, such as `nowhere#5`.
- `radar#44 waiting on radar#51, not done (working)`: the dependency is open and in scope, at
  the stage in the brackets. It counts in its own place while it is new, refining or ready.
- `radar#44 waiting, out of scope (Later is not a milestone of core)`: the group no longer
  covers the issue itself, and no other group does. The brackets name what the group no longer
  lists: the milestone, the project or area, or, for an issue with no milestone, `it has no
  milestone`.

An open dependency in scope is followed to its own dependencies, and the line names the one
where that walk ends: one whose own open dependencies all lead back to it, as in a cycle,
where each of two issues names the other. `through radar#47` names the issues between when
radar#44 reaches it through radar#47. The issue counts again once nothing holds it: the
dependency is done or back in scope, its "Depends on" line is gone, or the issue is back in its
group's lists.

When the queue holds fewer than `queue_low` issues, the daemon starts one investigator for
the group. Left out, `queue_low` is twice the work folders of the group's projects and of
the projects in its areas, or 2 when they have none; 0 starts no investigator. The
investigator holds no work folder and changes no file. It runs in the daemon's empty folder
for the group's first project, as a refiner or reviewer does (`docs/settings.md`, "Which
machine an agent runs on"). It reads each project's docs for planned work that is not built
and the open issues, and files an issue for each planned item no open issue covers
(`temet-work file`, `docs/commands.md`). It files none for a defect in merged work: review
blocks on a defect a pull request brings in, so the defect is fixed in that pull request.
It reads docs and code at the current head of each repository's default branch, not as a
checkout's files stand: it fetches, then reads with `git show` or in a separate checkout
outside the checkouts its brief names and the folder it runs in. Each issue it files goes in
the last milestone of the group's list unless it names another the group takes, and is in
the loop as soon as it is filed. A project's `investigate` setting adds lines to the
investigator's brief (`docs/settings.md`). Closing an issue is how a person says no to it:
the brief lists the issues a person closed in the group's projects and areas, as many as
fit, `temet-work closed GROUP` prints every one, and the investigator files none of them
again. The list holds issues the daemon saw open while syncing. A close in the tracker counts as a person's unless the daemon made it after
the issue's last pull request merged, or one of the issue's pull requests had merged before
it, since a pull request can close its issue as it merges. For the same reason the daemon
ignores a close while the issue merges. Reopening a done issue clears the merge. A
person who wants a listed issue built reopens it.

The investigation ends when the investigator runs `temet-work investigated GROUP` or its
session ends. An idle investigator is reminded and then stopped after `remind_after` and
`reminders`, like any agent the loop waits on. The next one starts once the queue is short
again and `investigate_every` minutes have passed since the last one ended: 120 when left
out, and at least 1. A group never investigated may start one at once. `temet-work status`
shows how many issues the group's queue holds, the count compared with `queue_low`, beside
`queue_low` itself, and `investigating: investigator-N` while one runs.

The daemon reaches herdr-core at `HC_TERMINAL_SOCKET`, else at
`$XDG_RUNTIME_DIR/herdr-core/default.sock`.

Settings at every level, from global down to one task, are in `docs/settings.md`. The
tables `[settings]` (with `[settings.<role>]` inside it), `[project.settings]`,
`[area.settings]` and `[[milestone]]` become `SettingSet` events recorded as set by
`file`. The daemon reads the file when it starts and again each time it is saved, and
applies what changed ("Changing the file while the daemon runs", below). A `model` table in any of them, or in a role's table, gives a model per
runtime: `[settings.model]` with `claude = "sonnet"` is the setting `model.claude`. A
plain `model = "..."` is recorded as `model.<runtime>` of the file's global runtime (its
`[settings]` `runtime`, else the build's default), and stops the daemon at start, naming
`model.<runtime>`, in a table whose scope and role run another runtime. A runtime a person
set by command counts for that as well as one the file gives, except where it is the
global runtime a person moved. A group's `model` and a project's `ci` are still accepted
and are read as settings at their level, so an existing file behaves as before.
temet-work does not deploy: `deploy`, `verify` and `run_in`, on a project or in a settings
table, are still accepted and not read, and the daemon names them in one line on standard
error each time it reads the file. A group's `model` is bound to the file's global runtime and never
stops the start; under a project on another runtime, that project's agents run their
runtime's default. A key the
daemon does not know is an error naming the key, and so is a key in a role's table that
takes no role (`docs/settings.md`, Roles). `sync_every` or `investigate` in a
`[[milestone]]`'s settings stops the daemon at start, naming the levels that read it
(`docs/settings.md`, "The settings"). A value that names a runtime or runner the
build does not have, or a model for such a runtime, stops the daemon at start, with the
ones it has listed, and so does a build with no default runtime or runner and no global
value for it. What a person or an agent has set since is not overwritten by the file; a
value taken out of the file is unset.

Listing a folder under `[[folder]]` is your choice to let authors work in it. A refiner,
reviewer, arbiter or investigator runs in a folder of the daemon's instead, `readers/PROJECT`
beside the event log, which the daemon makes before such an agent starts and never empties.
Before each agent starts in a folder, the `claude` runtime marks the folder trusted
(`hasTrustDialogAccepted`) in Claude Code's own user file, `.claude.json` in the folder
`CLAUDE_CONFIG_DIR` names, else in your home folder. It changes only that folder's entry
and leaves a folder already trusted alone. For a folder on another machine this happens
on that machine, in its user file ("A work folder on another machine", below). An agent
stopped at a prompt the daemon cannot answer is listed under Problems with its name, its
folder and the prompt, and the line goes when the agent goes on or ends. An agent whose
turn ended in an error, such as a usage limit, is listed the same way with the line its
turn ended on (`docs/architecture.md`, "Who coordinates").

Each project, folder and group in the file becomes an event in the log the first time the
daemon reads it, and again when the daemon finds it changed. One the file no longer lists
is removed by an event too (`FolderRemoved`, `ProjectRemoved`, `GroupRemoved`), and what is
in the loop finishes first:

- A removed folder that an issue holds stays until that issue lets it go and no agent
  that held it still runs; then it goes. No new author starts in it. A free one goes at
  once.
- A removed group takes no new issue and starts no investigation. Its issues in the loop
  (refining, ready, or further on) finish, and then it goes. Its new issues stay new.
- A removed project's issues are no longer synced or taken for refining. Those an agent
  works on finish, their pull requests merge and their issues close in the tracker as
  before, even though no group lists the project any more. They keep the settings the file
  gave the project and its milestones (`ci`, `merge`, `[project.settings]`,
  `[[milestone]]`), so they merge as they would have. Then it goes, with its new and ready
  issues, which no work folder is left for, its milestones and those settings. A setting a
  person gave it with `temet-work set` stays, for when the project is listed again.
- `temet-work status` marks what is still finishing: `; leaving` at the end of a project's
  or group's line, and a `Leaving` section listing each folder with the issue or agent that
  holds it. `status --json` gives a group `"leaving": true`.
- The checkout on disk is left alone: the daemon only stops using it.
- Listing the item in the file again adds it back, while it is still finishing or after
  it has gone.

## Changing the file while the daemon runs

The daemon watches the file's folder (inotify, on Linux), so a save is applied at once,
however the editor saves: by writing the file, or by renaming a new file over it. A file
that is a link is followed, and a save to the file it points at counts too. The daemon
reads the text and applies only what differs from the file it last applied, so a save
that changes nothing logs nothing. When the kernel drops events it could not queue, the
daemon reads the file again in case one of them was a save. `temet-workd --once` does not
watch.

A saved file the daemon refuses changes nothing: one it cannot read, one that does not
parse or holds a key it does not know, one whose settings name a runtime or runner the
build does not have, and one that would leave the build unable to start. What stops the
daemon at start is refused whole on a save, so no part of such a file is applied. The
daemon keeps the file it last applied and lists the reason under Problems, in `status` and
in the desktop app, as `config: PATH: REASON; the daemon keeps the file it last read`. The
next good save applies and clears it.

A save that changes `daemon_host` applies it too: the next agent started on another
machine reaches the daemon by the new name. An agent already running there keeps the
name it was started with.

The watch reads the file once as soon as it is in place, so a save made while the daemon
was starting is applied too. When the watch stops, as when the file's folder is removed,
`config` under Problems says so, and a later save is not applied until the daemon starts
again.

## A work folder on another machine

An agent can run on another machine, in a checkout there. Give the folder that machine
and say how the machine reaches the daemon:

```toml
daemon_host = "omit"      # this machine, as the other machine's ssh names it

[[folder]]
id = "radar-mac"
project = "radar"
machine = "mac"           # a machine herdr-core knows (`hc machine add`)
path = "/Users/me/projects/radar"
```

The daemon starts the agent through herdr-core on `machine`, with `TEMET_WORK_DAEMON=ssh://omit` in its
environment (`ssh://omit/PATH/TO/daemon.sock` when this daemon was started with
`TEMET_WORK_SOCKET`, so a second daemon on the same machine is reached too; the path
after the host is the daemon's socket there, and none means its default). Every `temet-work` command the agent runs then goes over
`ssh -o BatchMode=yes omit temet-work relay --build BUILD --host NAME [--socket PATH]`,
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
| SSH access back to the daemon's machine, under the name in `daemon_host` | `ssh -o BatchMode=yes omit true` on the other machine |
| `temet-work` on the `PATH` a non-interactive SSH session gets, and on the one herdr-core runs programs with there | `ssh mac temet-work parts` and `hc exec --on mac temet-work parts`, and `ssh omit temet-work parts` from the other machine |
| `temet-work` at the daemon's build | `ssh mac 'TEMET_WORK_DAEMON=ssh://omit temet-work status'`: at another build it is refused, naming both builds |
| The checkout at `path`, and the agent runtime (such as `claude`) | `ssh mac 'cd /Users/me/projects/radar && git status -sb && command -v claude'` |

The build is what `git describe --always --dirty` said where the program was built.
`temet-workd --build` prints the build of the installed binary, which is the running
daemon's only until the next install. `temet-work` has no flag that prints its own, so
the check is that `temet-work relay` on the daemon's machine does not refuse it. The relay
asks the running daemon its build, so the build of the `temet-work` that runs the relay
makes no difference. The refusal is one line that names the running daemon's build,
`refused: temet-work on mac is build X, the daemon is build Y: update it`. A `temet-work`
too old to send its build is refused as build `unknown` on `the other machine`. Two
clones of one commit can describe it differently (other tags, or a longer short hash),
and those count as different builds.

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
trusted: /Users/me/projects/radar on mac, for author-1
started: author-1 on mac in /Users/me/projects/radar (terminal mac/t3)
```

When the step fails, no terminal is started, and the start is listed under Problems in one
line naming the folder, the machine and the reason, such as the command missing from the
`PATH` herdr-core uses there:

```text
run author-1: cannot trust /Users/me/projects/radar on mac: temet-work is not on mac's PATH for programs herdr-core runs there; `hc exec --on mac which temet-work` checks it
```

A `temet-work` there with no `trust-folder` command is reported as older than the daemon,
and the line names the daemon's build, the one to update it to:

```text
run author-1: cannot trust /Users/me/projects/radar on mac: temet-work on mac is older than this daemon (build Y): update it
```

Once a minute the daemon also reads each live agent's session on its machine the same way:
herdr-core runs `temet-work agent-usage RUNTIME ...` there, which reads the agent's Claude Code
transcript or Codex rollout in that machine's own user files and prints the agent's context
and usage. A `temet-work` there without the command, or a machine that cannot be reached,
leaves the agent's last reading as it was, or its context and usage cells empty, and lists no
problem: the reading is shown, and the loop decides nothing on it.

Any other nonzero exit ends with the first line the command wrote to standard error, such as
`temet-work exited 1 on mac: /Users/me/.claude.json is not a JSON object`. The agent is
logged as not started (`AgentNotStarted`), which counts toward no limit, and a minute later the
daemon starts a fresh one; the line goes once a start succeeds.

A refiner, reviewer, arbiter or investigator on another machine runs in the daemon's folder for
its project at the same path as on the daemon's machine (`readers/PROJECT` beside the event
log), so that machine's user must be able to make that path. Before such an agent starts,
herdr-core runs `sh -c 'mkdir -p -- "$1" && shift && { [ $# -eq 0 ] || exec "$@"; }' sh PATH`
there, followed by the trust command when the runtime has one. It makes the folder, then
trusts it. A folder already there is left as it is. The program is `sh`, so a failure line
names `sh`, and ends with the first line the failing step wrote to standard error.

The daemon does not answer Claude Code's other first-run prompt, "Allow this read outside
the working directories?". On a new machine, start `claude --permission-mode auto` once in
the work folder and answer it with "Yes, and keep allowing": an unattended agent stops at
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

To send one command from your own shell the same way: `TEMET_WORK_DAEMON=ssh://omit temet-work status`.

## Sending work to one machine

The `machine` setting (`docs/settings.md`) names the machine whose work folders an issue's
authors may be given, and the machine its other agents run on. This project has a checkout
on the daemon's own machine (`local`) and one on a Mac. Agents for the issues in the milestone run on the Mac, and their reviewers
stay on the daemon's machine:

```toml
daemon_host = "omit"

[[project]]
id = "radar"
tracker = "github"
name = "temet-ai/radar"

[[folder]]
id = "radar-1"
project = "radar"
machine = "local"
path = "/home/me/src/radar-1"

[[folder]]
id = "radar-mac"
project = "radar"
machine = "mac"
path = "/Users/me/projects/radar"

[[milestone]]
of = "radar"
name = "Slack sign-in rework"

[milestone.settings]
machine = "mac"

[milestone.settings.reviewer]
machine = "local"

[[group]]
id = "group-1"
projects = ["radar"]
```

When no folder on that machine is free, the issue stays ready, even while a folder on
another machine is free, and its author starts when a folder on that machine is released.
`temet-work status` lists it as `radar#44 waiting for a work folder on mac`.

`machine` picks which `[[folder]]` an author is given, and so which machine it runs on. The
folder's own `machine` field still says where that folder is. A refiner, reviewer, arbiter or
investigator runs on the machine `machine` names, in the daemon's folder for its project, and
never waits for a work folder. The daemon's own machine is `local`, whatever its host name.

## Starting the daemon when anything asks

Under systemd, a socket unit lets anything that talks to the daemon start it: `temet-work`,
the desktop app and an agent's MCP calls. systemd holds the socket, so the daemon can be
stopped, can crash or can be restarting, and the next request still finds the socket. If
no daemon is running, that request starts one. The request waits in the socket's queue
until the daemon has read its log, then gets its answer.

```ini
# ~/.config/systemd/user/temet-workd.socket
[Unit]
Description=temet-work daemon's socket

[Socket]
ListenStream=%t/temet-work/daemon.sock
SocketMode=0600

[Install]
WantedBy=sockets.target
```

```ini
# ~/.config/systemd/user/temet-workd.service
[Unit]
Description=temet-work daemon
Requires=temet-workd.socket
After=temet-workd.socket

[Service]
ExecStart=%h/.local/bin/temet-workd
Restart=always
RestartSec=5

[Install]
WantedBy=default.target
```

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
`temet-work-app --version` and `--build` print its version and build.
