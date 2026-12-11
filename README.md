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

temet-work works through a project's issues with coding agents, from a plan to merged
code. Its daemon, `temet-workd`, gives each issue a refiner, an author
and a reviewer in turn, as Claude Code, Codex, Gemini CLI or opencode sessions in terminals of
[herdr-core](https://herdr.dev), a terminal server, or of tmux, and starts the next issue as
soon as a work folder is free. When a reviewer blocks a change on a check of its plan, an
arbiter agent rules instead of waiting for you. You can overturn the ruling afterwards. It
is for a developer whose issues are in GitHub, GitLab or Jira and whose code is on GitHub or
GitLab.

**Status:** alpha, built from source; there is no release yet. It runs on Linux, and a work
folder can be on a Mac.

![temet-work's issues moving across a board of stages from new to done, with the refiners, authors and reviewers working on them listed below, from 13:16 to 19:10 on 27 November 2026](docs/images/board.gif)

temet-work's daemon working on temet-work's own issues on 27 November 2026: between 13:16
and 19:10, 19 issues went from new to done, with up to five agents at once sharing two work
folders.

## Get started

[Install](docs/user-guide/install.md) lists what the machine needs. To build and install the
daemon and the command line:

```sh
cargo install --git https://github.com/temet-ai/temet-work --locked --root ~/.local temet-work
```

[Install](docs/user-guide/install.md) also installs the desktop app.
[Set it up](docs/user-guide/setup.md) starts the database, adds a project and starts the
daemon. [Your first issue](docs/user-guide/first-issue.md) chooses which issues it takes
and how to write one it can plan.

## What it does

### The loop

An issue goes through new, refining, ready, working, in review, fixing, arbitration, merging
and done, worked by a refiner, an author and a reviewer, with an arbiter when a reviewer
blocks on a check that does not hold. [How an issue runs](docs/user-guide/how-an-issue-runs.md) has each stage.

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
