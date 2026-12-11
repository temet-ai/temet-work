# temet-work

temet-work works through a project's issues with coding agents, from a plan to merged code. Its daemon, `temet-workd`, runs Claude Code, Codex, Gemini CLI or opencode sessions in terminals of herdr-core, a terminal server, or of tmux, and starts the next issue as soon as a work folder is free.

It is alpha software, built from source; there is no release yet. It runs on Linux, and a work folder can be on a Mac.

## Who it is for

It is for a developer whose issues are in GitHub, GitLab or Jira and whose code is on GitHub or GitLab, and who wants agents to take those issues through to merged pull requests. [Install](install.md) lists what the machine needs.

Once the daemon runs, its group takes every open issue of its projects, and each issue uses at least three agent sessions on your own account; [Set it up](setup.md#6-start-the-daemon) says how to limit that first.

## How an issue goes through it

An issue goes through nine stages: new, refining, ready, working, in review, fixing, arbitration, merging and done. The refiner writes the plan, the author writes the code and opens the pull request, and the reviewer approves it or blocks it. A block that names a check that does not hold goes to an arbiter, which rules on each point. The daemon starts each agent, waits for CI, merges and closes the issue ([How an issue runs](how-an-issue-runs.md)).

You can overturn an arbiter's ruling. Before the merge, the overturn changes where the issue goes next. After the merge it is only recorded. Either way it proposes a rule for you to keep or drop ([Decisions and rules](decisions.md)).

Three programs talk to the daemon: the command line `temet-work`, an MCP server started with `temet-work mcp`, and the desktop window `temet-work-app`. They send the same commands and read the same views. The daemon keeps its state in PostgreSQL, and agents keep running in their terminals while it is down.

## Guide pages

Start

- [Install](install.md): prerequisites and installing from source.
- [Set it up](setup.md): the database, the machine file, the first project and the daemon.
- [Your first issue](first-issue.md): which issues the group takes and how to write one the refiner can plan.

Use it

- [How an issue runs](how-an-issue-runs.md): the stages from new to done, and who works in each.
- [How an issue's agents work together](working-together.md): messages between agents, notes, questions to the arbiter, and what you see of them.
- [Watching the work](watching.md): status, issue views, the desktop app, the status page and the MCP server.
- [Decisions and rules](decisions.md): arbiter rulings, choices agents record, overturning, rules, and who may run which command.
- [Agents and runtimes](agents-and-runtimes.md): which runtime, model and effort each role runs.
- [Holding and stopping](holding-and-stopping.md): pausing the daemon, stopping an agent, and resuming one.
- [Work on other machines](machines.md): work folders reached over SSH.

Reference

- [Troubleshooting](troubleshooting.md): the failures a new user meets first.
- [Reference documents](reference.md): the detailed documents in the repository.
