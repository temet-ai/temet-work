# Security policy

temet-work runs coding agents and commands on your machine. Its daemon uses the GitHub
CLI, `gh`, with the sign-in `gh` already has, to read, comment on and close issues and to
merge pull requests. For a project whose code host is GitLab it uses `glab` the same way,
to read merge requests and merge them. It starts Claude Code sessions with
`--permission-mode auto` in herdr-core terminals. A security problem is any way for someone
other than you to make it do one of these, or to read a token it passes on.

## Reporting a vulnerability

Report it privately through GitHub: on [temet-ai/temet-work](https://github.com/temet-ai/temet-work),
open the **Security** tab and choose **Report a vulnerability**. Please do not open a public
issue for it.

Say what you found, how to reproduce it, and which version (`temet-work parts` prints it)
and platform you used. We aim to reply within a week. Fixes ship in the next release rather
than as patches to older ones.

## Supported versions

Only the latest release is supported.

## What temet-work does with your credentials

temet-work has no setting for a credential. GitHub access goes through `gh` and its own
sign-in, and GitLab access through `glab` and its own. When `GITHUB_TOKEN` or `GH_TOKEN`
is set in the daemon's environment, the daemon passes it to each agent it starts, with
`HTTPS_PROXY`, `NO_PROXY` and `NODE_EXTRA_CA_CERTS`, over herdr-core's local socket.
temet-work writes none of these to disk.

Each agent the daemon starts gets a random 256-bit secret in `TEMET_WORK_AGENT_TOKEN`, which
tells the daemon which agent sent a command (`docs/commands.md` says what it checks and
what it does not). The daemon makes the secret when it starts the agent and passes it, in
the agent's environment, over herdr-core's local socket; herdr-core passes it to the other
machine for an agent there, and that agent sends it back with each command over SSH. The
event log keeps the secret's SHA-256 digest, and the secret is in no log or reply.
herdr-core's socket is a same-user control channel for every terminal: any process of the
user, an agent included, can type into any terminal through it, and `docs/commands.md` lists
what that gets past.

A command that changes something and names no agent (`hold`, `move`, `set` and the rest) is
a person's, and the daemon does it only when the request carries the person token from
`~/.config/temet-work/person-token` (mode 0600), on the socket, through the SSH relay and over
TCP alike. The daemon makes that file when it starts and it is missing. Each agent's
environment holds `TEMET_WORK_PERSON_TOKEN` set to empty, so `temet-work` in an agent's shell
sends no token and reads no file, even with the agent's own variables unset. The TCP token
admits a connection only and never makes the sender a person. The boundary has a limit: an
agent runs as the person's user, so on a machine that holds the person-token file it can read
the file on purpose, or unset `TEMET_WORK_PERSON_TOKEN` too and run `temet-work` under a
terminal, and it passes as the person. A secret read from another agent's environment passes
as that agent. Run agents as another user to keep those credentials separate. Copy the
person-token file only to machines where a person works; never export
`TEMET_WORK_PERSON_TOKEN` from a shell profile, since agents' shells read the profile too.

The event log (`docs/privacy.md`) records the text `gh` or `glab` returns when it refuses
a merge, so a refusal that prints a secret puts it in the log. temet-work sets no file
permissions itself: the config file, the event log and the daemon's socket get the
permissions your umask gives them.

## Claude Code sandbox

The [`sandbox` setting](docs/settings.md#claude-code-sandbox) is off by default.
When enabled for a role, temet-work asks Claude Code to fail if it cannot start its
sandbox and disables requests to retry commands outside it. This applies on both
start and resume. The daemon itself runs outside the sandbox.

Claude Code limits writes by shell commands, including Bash and its child processes,
to working and temporary folders and any other allowed paths. temet-work allows the
agent's folder and, for authors, each assigned worktree and the corresponding checkout's
`.git`. Other worktrees share those Git objects and refs. Claude Code can merge additional
paths and hosts from user and project settings.

The network proxy allows the repositories' clone hosts and their subdomains,
`api.anthropic.com` and any `sandbox_hosts`. The [permission mode](https://code.claude.com/docs/en/sandbox-reference)
can allow other hosts, including without a prompt under `bypassPermissions`. Unix
sockets remain accessible so commands can reach temet-workd and herdr-core. This also
allows access to other local services through their sockets.

These settings add no read restrictions. The person-token file can still be readable,
and credentials passed in the environment remain available to the agent. Claude Code's
Read, Edit, Write and WebFetch tools run outside the sandbox and follow its permission
rules. Hooks, MCP servers and the status line also run outside it.
