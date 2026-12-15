<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/user-guide/images/temet-work-logo-dark.svg">
  <img alt="temet-work" src="docs/user-guide/images/temet-work-logo-light.svg" width="260">
</picture></h1>

<p align="center">
  <a href="docs/user-guide/README.md">Guide</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="docs/commands.md">Commands</a> ·
  <a href="docs/privacy.md">Privacy</a>
</p>

temet-work works through a project's issues with coding agents, from a plan to merged code.
Its daemon, `temet-workd`, takes each issue through the stages of its project's flow: a
refiner plans it, two reviewers check the plan, an author writes the code and a reviewer
checks the pull request. The agents are Claude Code, Codex, Gemini CLI, opencode or
Antigravity CLI sessions in terminals of [herdr-core](https://herdr.dev), a terminal server,
or of tmux, and the daemon starts the next issue as soon as a work folder is free. When a
reviewer asks for a revision, an arbiter agent rules on each point instead of waiting for
you. You can overturn the ruling afterwards. It is for a developer whose issues are in
GitHub, GitLab or Jira and whose code is on GitHub or GitLab.

**Status:** alpha. It runs on Linux and macOS.

![temet-work's issues moving across a board of stages from new to done, with the refiners, authors and reviewers working on them listed below, from 13:16 to 19:10 on 27 November 2026](docs/images/board.gif)

temet-work's daemon working on temet-work's own issues on 27 November 2026: between 13:16
and 19:10, 19 issues went from new to done, with up to five agents at once sharing two work
folders.

## Get started

Paste this line into your own coding agent, such as Claude Code or Codex:

```text
Read https://github.com/temet-ai/temet-work/blob/main/docs/user-guide/setup.md, then set up temet-work for me.
```

It installs temet-work, starts the database, adds a project and starts the daemon, which
takes no issue until you run `temet-work resume`. It asks you first which project to add,
which coding agent to run, how much it may use and what it may install.

To do it yourself, install the daemon, `temet-workd`, and the command line, `temet-work`,
with [Homebrew](https://brew.sh), and follow [Set it up](docs/user-guide/setup.md):

```sh
brew install temet-ai/temet-work/temet-work
```

[Install](docs/user-guide/install.md) lists what the machine needs, and covers mise,
building from source and the desktop app.
[Your first issue](docs/user-guide/first-issue.md) chooses which issues it takes and how
to write one it can plan.

## What it does

### The flow

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/user-guide/images/default-flow-dark.svg">
  <img alt="The default flow. plan by the refiner, then plan-review by plan-architect and plan-specialist, then implement by the author, then review by code-reviewer while CI runs, then merge (squash, after CI), and the issue closes. Each review has one round. A REVISE at either review goes to the arbiter. Points it upholds go back to plan or to implement, and once they are fixed the issue goes past that review without running it again. With none upheld, the issue goes on to the next stage." src="docs/user-guide/images/default-flow-light.svg" width="100%">
</picture>

An issue goes through the stages of its project's flow, `.temet/flow.toml`, or of the
default flow above when the project has none. A REVISE, a reviewer's request for a revision,
goes to an arbiter. You can set an issue to wait, run it only up to a stage, and run a
milestone up to a stage ([Holding and stopping](docs/user-guide/holding-and-stopping.md)), or
start a stage or move an issue to a stage by hand
([How an issue runs](docs/user-guide/how-an-issue-runs.md#starting-a-stage-or-moving-an-issue-yourself)).
[How an issue runs](docs/user-guide/how-an-issue-runs.md) has each stage, and
[Schedules](docs/user-guide/schedules.md) covers work the daemon starts at a time or when
something changes in the project.

### How it runs

![temet-workd in the middle; the temet-work CLI and its MCP server send it the same commands; it drives herdr-core terminals, GitHub, GitLab and Jira; an agent on another machine reaches it over SSH](docs/images/how-it-runs.png)

`temet-workd` holds the state in PostgreSQL and keeps running with no window open. The
`temet-work` command line, its MCP server and the desktop window `temet-work-app` send it
the same commands. [Watching the work](docs/user-guide/watching.md) covers the views, and
[Work on other machines](docs/user-guide/machines.md) the agents that reach it over SSH.

### Settings

![The settings chain: task, milestone, project, area, global, built in, with a role's value read before the value for all roles at each level](docs/images/settings.png)

Every setting is looked up in one chain, from one issue up to the built-in default. The
exception is the runtime, model and effort of an agent, which come from the group's
`[[agent]]` entry unless a person or a plan sets them on the issue.
[Agents and runtimes](docs/user-guide/agents-and-runtimes.md) covers that exception, and
[Settings](docs/settings.md) lists every key.

### Decisions

![An arbiter's ruling is recorded as a decision; a person overturns it with temet-work overturn; the overturn proposes a rule; temet-work proposal RULE keep adds it to the instructions of every agent started afterwards](docs/images/decisions.png)

Rulings and the choices agents make are recorded as decisions you can read and overturn.
[Decisions and rules](docs/user-guide/decisions.md) covers overturning, the rules an overturn
proposes, and which commands only a person may run. A kept rule goes into the instructions
the daemon writes for every agent it starts afterwards.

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
