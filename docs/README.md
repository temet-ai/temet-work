# temet-work documentation

Start with the [project overview](../README.md) for what temet-work does and how to install
it. These docs follow the source revision you are reading.

## Use temet-work

- [User guide](user-guide/README.md): installing, setting up and running temet-work, by what you
  come to do.
- [Configuring temet-work](configuration.md): the project file and the machine file, example
  setups to start from, worktrees and main folders, groups and the work they do, agents
  and their runtimes, Jira, GitLab, and checkouts on other machines.
- [Settings](settings.md): the chain from global down to one issue, every key, and how to set
  and read them.
- [Commands](commands.md): every `temet-work` command, who may run each command, overturning a
  decision, and the MCP server.
- [Areas](areas.md): projects that work together and share one tracker project.
- [What temet-work holds](objects.md): the objects every command and view is about, and the
  loop an issue goes through.
- [What temet-work stores and sends](privacy.md): each file it writes and each request it
  makes.

## Develop temet-work

- [Contributing](../CONTRIBUTING.md): prerequisites, building and testing.
- [AGENTS.md](../AGENTS.md): the commands and rules every change keeps.
- [Architecture](architecture.md): processes, crates, the rules the tests enforce, and what
  comes next.
- [Extending from outside the repository](extensions.md): the design decided for adding a
  tracker, runner, runtime or check as an extension; not built yet.
- [Releasing](RELEASING.md): versions, release artifacts and distribution.
- [`animations/`](animations/): the HyperFrames project the README's clip and diagrams are
  rendered from. `npm run render` writes `images/board.gif` and `npm run render:stills` the
  three diagrams.

## Research and findings

The research that shaped temet-work, kept as a record of what was found on 26 November 2026.

- [Research for a work app](research.md): what earlier agent fleets showed, the tools that
  already exist, and a first architecture.
- [How the research fleet ran](findings/fleet-run.md): what the group of agent sessions that
  did this research needed from outside, and where they waited.
- [What temet-work can take from mike fleets](findings/mike-fleets.md): the parts of mike, a
  proxy that records Claude Code sessions and runs groups of them, that temet-work could reuse.
- [herdr-core: what a daemon can rely on](findings/herdr-core.md): labels, events, screens
  and agent states, measured on herdr-core 0.1.22.
- [Agents settling a review dispute](findings/agent-talk.md): an author, a reviewer and an
  arbiter disputing one review comment by messaging each other, timed.
- [GPUI and gpui-component](findings/gpui.md): build times, versions and what the libraries
  gave a one-window app.
