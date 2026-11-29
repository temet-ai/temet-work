# temet-work

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-run">First run</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="docs/commands.md">Commands</a> ·
  <a href="docs/privacy.md">Privacy</a>
</p>

temet-work works through a project's issues with coding agents, from a plan to merged,
deployed and verified code. Its daemon, `temet-workd`, gives each issue a refiner, an author
and a reviewer in turn, as Claude Code or Codex sessions in terminals of
[herdr-core](https://herdr.dev), a terminal server, and starts the next issue as soon as a
work folder is free. When the review rounds run out, an arbiter agent rules instead of
waiting for you, and you can overturn the ruling afterwards. It is for a developer whose
issues are in GitHub or Jira and whose code is on GitHub or GitLab.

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
- `claude` (Claude Code) or `codex`, installed and signed in.

```sh
cargo install --git https://github.com/temet-ai/temet-work --locked temet-work
```

This installs `temet-workd`, the daemon, and `temet-work`, its command line, into
`~/.cargo/bin`. Agents run `temet-work` to report each step, so it must be on the `PATH`
their terminals get.

## First run

Write `~/.config/temet-work/config.toml` with a project, a work folder (a checkout of the
project that agents work in) and a group:

```toml
[[project]]
id = "watch"
tracker = "github"
name = "ankh-morpork/watch"

[[folder]]
id = "watch-1"
project = "watch"
path = "/home/me/src/watch-1"

[[group]]
id = "group-1"
name = "Group 1"
projects = ["watch"]
```

Start the daemon, and from another terminal see what it is doing:

```sh
temet-workd
temet-work status
```

`status` lists each issue with its stage, each agent with what it is doing, and the
decisions and problems that need you. Part of its Issues list on temet-work's own daemon:

```text
Issues
  temet-work#12  in review, round 1  Areas, stage 2: one issue across several repositories
  temet-work#15  ready  Choose the machine through the settings chain
  temet-work#30  refining  Two deploys of one project run at once, and the earlier merge stays stuck in Deploying
```

With one work folder, one author works at a time. Each issue starts at least three agent
sessions, a refiner, an author and a reviewer, on your Claude Code or Codex account, on the
model the `model` setting names. The group takes every open issue, in milestone order, so
start with a repository whose open issues you want worked, or list the `milestones` it should
take. Stop
the daemon with Ctrl-C; the agents keep running in their terminals, and the next
`temet-workd` carries on with them. [Configuring temet-workd](docs/configuration.md)
covers deploy and verify commands, more folders, Jira, areas, and work folders on other
machines.

## What it does

### The loop

An issue goes through refining, ready, working, in review, fixing, merging, deploying,
verifying and done. The steps that need judgement are agents': the refiner writes the plan,
the author writes the code and opens the pull request, the reviewer approves or blocks with
the points to fix, and an arbiter rules when the review rounds (three unless a setting says
otherwise) end with the reviewer still blocking. The daemon does the rest in code. It starts an author when a work folder is free
and the issues named on the issue's "Depends on" lines are done, waits for CI, merges, runs
the project's deploy and verify commands, and closes the issue. An idle agent that an issue
waits on is reminded after 10 and 20 minutes, and replaced after 30.

### How it runs

![temet-workd in the middle; the temet-work CLI and its MCP server send it the same commands; it drives herdr-core terminals, GitHub, GitLab and Jira, and a project's deploy and verify commands; an agent on another machine reaches it over SSH](docs/images/how-it-runs.png)

`temet-workd` holds all the state, writes each change to an event log, and keeps running
with no window open. The `temet-work` command line and its MCP server send it the same
commands and read the same views; `temet-work mcp` offers `status`, `issue`, `screen` and
`settings` to an agent's MCP client, and `--allow act` adds the commands that change
something. Agents run in herdr-core terminals,
which outlive the daemon. A work folder can be on another machine; the agent there reaches
the daemon over SSH, and no port is opened. There is no desktop window yet.

### Settings

![The settings chain: task, milestone, project, area, global, built in, with a role's value read before the value for all roles at each level](docs/images/settings.png)

The runtime and model an agent uses, the number of review rounds, the deploy command and the
other settings are looked up in one chain: task, milestone, project, area, global, then the
built-in default. At each level the daemon reads a role's own setting, such as the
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
none of the commands that are a person's. [Commands](docs/commands.md) lists who may run
each one.

## Privacy

temet-work keeps its configuration and event log under your home folder, and marks
each work folder trusted in Claude Code's `~/.claude.json`. It reaches GitHub through its
own client for GitHub's REST API, GitLab through `glab`, Jira through `curl`, and the agents through herdr-core,
and the Claude Code or Codex sessions it starts send what they send to Anthropic or OpenAI.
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
