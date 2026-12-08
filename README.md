# temet-work

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-run">First run</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="docs/commands.md">Commands</a> ·
  <a href="docs/privacy.md">Privacy</a>
</p>

temet-work works through a project's issues with coding agents, from a plan to merged
code. Its daemon, `temet-workd`, gives each issue a refiner, an author
and a reviewer in turn, as Claude Code, Codex, Gemini CLI or opencode sessions in terminals of
[herdr-core](https://herdr.dev), a terminal server, and starts the next issue as soon as a
work folder is free. When the review rounds run out, an arbiter agent rules instead of
waiting for you, and you can overturn the ruling afterwards. It is for a developer whose
issues are in GitHub, GitLab or Jira and whose code is on GitHub or GitLab.

**Status:** alpha, built from source; there is no release yet. It runs on Linux, and a work
folder can be on a Mac.

![temet-work's issues moving across a board of stages from new to done, with the refiners, authors and reviewers working on them listed below, from 13:16 to 19:10 on 27 November 2026](docs/images/board.gif)

temet-work's daemon working on temet-work's own issues on 27 November 2026: between 13:16
and 19:10, 19 issues went from new to done, with up to five agents at once sharing two work
folders.

## Install

You need Rust 1.98 or later to build it, and on the machine that runs it:

- [herdr-core](https://herdr.dev) (`hc`), running: `hc ls` answers;
- a GitHub token in `GITHUB_TOKEN` or `GH_TOKEN`, or `glab`, signed in to GitLab, for the
  code host;
- an agent runtime, installed and signed in: `claude` (Claude Code), `codex`, `gemini`
  (Gemini CLI) or `opencode`;
- a PostgreSQL 19 database for the daemon's state, or Docker, in which
  `scripts/postgres-server` starts one.

```sh
cargo install --git https://github.com/temet-ai/temet-work --locked --root ~/.local temet-work
```

This installs `temet-workd`, the daemon, and `temet-work`, its command line, into
`~/.local/bin`, where the systemd unit in `docs/configuration.md` runs the daemon from and
`scripts/install-app` puts the desktop app. Agents run `temet-work` to report each step, so
it must be on the `PATH` their terminals get.

Agents building and testing at once can take a machine out of memory. `scripts/build-gate/install`
puts every heavy cargo build on the machine through one limit; see
[`scripts/build-gate/README.md`](scripts/build-gate/README.md).

## First run

Start a database, and put its address in a file only you may read. From a checkout of this
repository:

```sh
scripts/postgres-server temet-work-pg 5432
(umask 077 && printf 'postgres://temet_work:%s@127.0.0.1:5432/temet_work\n' \
  "$(cat ~/.config/temet-work/postgres/temet-work-pg/temet_work)" \
  > ~/.config/temet-work/database)
```

The machine file below names that file in `[store] database`. Once it does, `temet-workd
migrate` makes the database's tables ([The database](docs/configuration.md#the-database)).

Add a project from its checkout on your machine. `temet-work add` reads the repository,
asks how many authors work at once and which group and agent take its issues, and writes
temet-work's two files: `.temet-work/config.toml` in the repository, in a pull request you
merge, and the project's entry in `~/.config/temet-work/config.toml`
([Adding a project](docs/commands.md#adding-a-project)):

```sh
temet-work add /home/me/src/watch
```

Or write `~/.config/temet-work/config.toml` yourself, with the database, the project, an agent
and a group:

```toml
# ~/.config/temet-work/config.toml
[store]
database = "file:/home/me/.config/temet-work/database"  # where the database's address is: env:NAME or file:PATH, the variable or the file only you may read that holds postgres://...; the daemon does not start without it

[[project]]
id = "watch"  # a short name, used in issue ids such as rota#12
repo = "github:ankh-morpork/watch"  # the code host and its name for the repository, as host:owner/name
path = "/home/me/src/watch"  # the person's own checkout of the repository on this machine
authors = 1  # how many authors work at once, each in a git worktree temet-work makes of path; "main" for one author in path itself

[[agent]]
id = "sonnet"  # a short name the groups' roles use
runtime = "claude"  # the runtime that runs it, by its id in this build; temet-work parts lists them
model = "sonnet"  # the model, as the runtime names it; a runtime that reaches other providers takes provider/model
effort = "medium"  # how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)

[[group]]
id = "group-1"  # a short name
projects = ["watch"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]  # the stages it runs, from refine, author, review, arbitrate, investigate, analyse and gate; it starts no other agent
agent = "sonnet"  # the [[agent]] each role it runs is started as
```

`temet-work check` reads the file and says what would run, starting nothing.

Make the database's tables, start the daemon, and from another terminal see what it is
doing:

```sh
temet-workd migrate
temet-workd
temet-work status
```

`status` lists each issue with its stage, each agent with what it is doing, and the
decisions and problems that need you. Part of its Issues list on temet-work's own daemon:

```text
Issues
  temet-work#12  in review, round 1  Areas, stage 2: one issue across several repositories
  temet-work#15  ready  Choose the machine through the settings chain
  temet-work#30  refining  Show which runtime each agent runs in the issue's view
```

With `authors = 1`, one author works at a time, in a git worktree of your checkout that
temet-work makes. Each issue starts at least three agent sessions, a refiner, an author and
a reviewer, on your Claude Code account, with the agent's model and effort. The group takes
every open issue, in milestone order, so start with a repository whose open issues you want
worked, or list the `milestones` it should take. Stop the daemon with Ctrl-C; the agents keep
running in their terminals, and the next `temet-workd` carries on with them.
[Configuring temet-work](docs/configuration.md) covers the project's own file, more authors,
other runtimes, Jira, areas, and checkouts on other machines.

## What it does

### The loop

An issue goes through refining, ready, working, in review, fixing, merging and done. The steps that need judgement are agents': the refiner writes the plan,
the author writes the code and opens the pull request, the reviewer works its points through
with the author, who pushes fixes during the review, then approves or blocks with the points
still open, and an arbiter rules when the review rounds (three unless a setting says
otherwise) end with the reviewer still blocking. The daemon does the rest in code. It starts an author when a work folder is free
and the issues it is blocked by (GitHub's own blocked-by links) are done, waits for CI, merges each
repository's pull request in turn, and closes the issue. An idle agent that an issue
waits on is reminded after 10 and 20 minutes, and replaced after 30.

### How it runs

![temet-workd in the middle; the temet-work CLI and its MCP server send it the same commands; it drives herdr-core terminals, GitHub, GitLab and Jira; an agent on another machine reaches it over SSH](docs/images/how-it-runs.png)

`temet-workd` holds all the state, writes each change to its PostgreSQL database, and keeps running
with no window open. The `temet-work` command line and its MCP server send it the same
commands and read the same views; `temet-work mcp` offers `status`, `issue`, `screen` and
`settings` to an agent's MCP client, and `--allow act` adds the commands that change
something. Agents run in herdr-core terminals,
which outlive the daemon. A work folder can be on another machine; the agent there reaches
the daemon over SSH, and no port is opened. There is no desktop window yet.

### Settings

![The settings chain: task, milestone, project, area, global, built in, with a role's value read before the value for all roles at each level](docs/images/settings.png)

The number of review rounds, the merge method, the machine an agent runs on and the other
settings are looked up in one chain: task, experiment, milestone, project, area, global,
then the built-in default. The runtime, model and effort an agent runs come from the agent
its group names for the role, unless a person or a plan sets one for the issue, or an
experiment gives one to a share of the project's new issues. At each level the daemon reads a role's own setting, such as the
reviewers', before the one for every role. `temet-work settings watch#12 --role reviewer` lists
each setting in effect and the level that set it, and [Settings](docs/settings.md) lists
every key.

### Decisions

![An arbiter's ruling is recorded as a decision; a person overturns it with temet-work overturn; the overturn proposes a rule; temet-work proposal RULE keep adds it to every new brief](docs/images/decisions.png)

When the review rounds end with the reviewer still blocking, an arbiter rules, and the ruling
is recorded as a decision with its two options, merge or fix first. The loop carries on at
once. `temet-work status` lists the decisions, and `temet-work overturn DECISION OPTION
REASON` changes one: before the merge the issue goes back to its author or merges, and after
the merge the loop leaves it as it is. Every overturn proposes a rule, and `temet-work
proposal RULE keep` adds the rule to every brief written afterwards. The daemon checks who
sent each command: an agent may run only its own role's step on the issue it works on, and
propose a change to the instructions to the gate, and none of the commands that are a
person's. [Commands](docs/commands.md) lists who may run each one.

## Privacy

temet-work keeps its configuration under your home folder and its state in the PostgreSQL
database you name, deletes agents' state changes and finished writes after 30 days, and marks
each work folder trusted in Claude Code's `~/.claude.json`. It reaches GitHub through its
own client for GitHub's REST API, GitLab through `glab`, Jira through `curl`, and the agents through herdr-core,
and the agent sessions it starts send what they send to their model's provider, such as
Anthropic, OpenAI, Google or OpenRouter.
[What temet-work stores and sends](docs/privacy.md) lists each file and request, and
[SECURITY.md](SECURITY.md) says how to report a security problem.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build temet-work and run its tests,
[AGENTS.md](AGENTS.md) holds the rules every change keeps, whether a person or an agent makes
it, and [the architecture](docs/architecture.md) says how the code is divided.

## Licence

MIT, see [LICENSE](LICENSE).

temet-work is an independent project, not affiliated with or endorsed by Anthropic, OpenAI,
GitHub, GitLab or Atlassian. Their product names are their trademarks.
