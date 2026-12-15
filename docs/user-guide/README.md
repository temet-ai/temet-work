# temet-work

temet-work works through a project's issues with coding agents, from a plan to merged code. Its daemon, `temet-workd`, runs Claude Code, Codex, Gemini CLI, opencode or Antigravity CLI sessions in terminals of herdr-core, a terminal server, or of tmux, and starts the next issue as soon as a work folder is free.

It is alpha software. It runs on Linux and macOS.

## Who it is for

It is for a developer whose issues are in GitHub, GitLab or Jira and whose code is on GitHub or GitLab, and who wants agents to take those issues through to merged pull requests. [Install](install.md) lists what the machine needs.

Once the daemon runs, its group takes every open issue of its projects, and on the default flow each issue uses at least five agent sessions on your own account: a refiner, two plan reviewers, an author and a code reviewer; [Set it up](setup.md) says how to limit that first, and starts the daemon held.

## How an issue goes through it

An issue goes through the stages of its project's flow. A project without a flow of its own runs on the default one: `plan`, where the refiner writes the plan; `plan-review`, where two reviewers check it; `implement`, where the author writes the code and opens the pull request; `review`, where a code reviewer approves it or asks for a revision; and `merge`. A request for a revision at either review goes to an arbiter, which rules on each point. The daemon starts each agent, waits for CI, merges and closes the issue ([How an issue runs](how-an-issue-runs.md)).

You can overturn an arbiter's ruling. Before the merge, the overturn changes where the issue goes next. After the merge it is only recorded. Either way it proposes a rule for you to keep or drop ([Decisions and rules](decisions.md)).

Three programs talk to the daemon: the command line `temet-work`, an MCP server started with `temet-work mcp`, and the desktop window `temet-work-app`. They send the same commands and read the same views. The daemon keeps its state in PostgreSQL, and agents keep running in their terminals while it is down.

## Guide pages

Start

- [Set it up](setup.md): the line to paste into your own coding agent, and the steps it follows, from installing to the first project.
- [Install](install.md): prerequisites, installing with Homebrew, with mise or from source, and running the daemon.
- [Your first issue](first-issue.md): which issues the group takes and how to write one the refiner can plan.

Use it

- [How an issue runs](how-an-issue-runs.md): the stages of the default flow, who works in each, starting a stage or moving an issue to a stage by hand, and how a flow of your own changes them.
- [How an issue's agents work together](working-together.md): messages between agents, notes, questions to the arbiter, and what you see of them.
- [Watching the work](watching.md): status, issue views, the desktop app, the status page and the MCP server.
- [Decisions and rules](decisions.md): arbiter rulings, choices agents record, overturning, rules, and who may run which command.
- [Agents and runtimes](agents-and-runtimes.md): which runtime, model and effort each role runs.
- [Holding and stopping](holding-and-stopping.md): holding the daemon, running or pausing a milestone or an issue's workflow, and stopping an agent.
- [Schedules](schedules.md): runs at a time or on a change in the project, the shipped schedules and `temet-work schedule`.
- [Work on other machines](machines.md): work folders reached over SSH.

Reference

- [Troubleshooting](troubleshooting.md): the failures a new user meets first.
- [Reference documents](reference.md): the detailed documents in the repository.
