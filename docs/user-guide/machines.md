# Work on other machines

An author can work in a folder on another machine than the one the daemon runs on.

The agent there reaches the daemon over SSH, and no port is opened.

Or run a daemon on each machine, all on one database. Each works the projects its own machine file lists, and all of them show everything: see [More than one daemon on one database](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#more-than-one-daemon-on-one-database). A machine that runs its own daemon is not listed as another daemon's checkout.

## Add the checkout

List the other machine's checkout under the project, and name this machine as the other machine reaches it:

```toml
# ~/.config/temet-work/config.toml
daemon_host = "hex"

[[project]]
id = "watch"
repo = "github:ankh-morpork/watch"
path = "/home/me/src/watch"
authors = 2

[[project.checkout]]
machine = "mac"
path = "/Users/me/src/watch"
authors = 2
```

`daemon_host` is this machine's name as the other machine reaches it over SSH. Without it the daemon starts no agent on another machine and lists a problem naming `machine` and `daemon_host`. `machine` is a machine herdr-core knows; add it with `hc machine add`. `authors` works there as on this machine, and is 1 when left out. temet-work makes, sets up and removes that machine's worktrees through herdr-core, at the same path they have on this machine, under `~/.local/state/temet-work/worktrees`, so the other machine's user must be able to make that path.

A refiner, reviewer, arbiter or investigator on the other machine runs in a shared folder of its own: `readers` in the worktrees folder of the checkout there.

## What the other machine needs

The agent starts with `TEMET_WORK_DAEMON=ssh://hex` in its environment, and each `temet-work` command it runs goes over `ssh -o BatchMode=yes hex temet-work relay ...`, which hands the request to the daemon's local socket. Each of the five needs has a check:

| Needs | Check |
|---|---|
| SSH access from the daemon's machine | `ssh -o BatchMode=yes mac true`, on the daemon's machine |
| SSH access back to the daemon's machine, under the name in `daemon_host` | `ssh -o BatchMode=yes hex true`, on the other machine |
| `temet-work` on the `PATH` of a non-interactive SSH session and of the programs herdr-core runs there | `ssh mac temet-work parts` and `hc exec --on mac temet-work parts` from the daemon's machine, and `ssh hex temet-work parts` from the other machine |
| `temet-work` at the daemon's build | `ssh mac 'TEMET_WORK_DAEMON=ssh://hex temet-work status'`; at another build it is refused, naming both builds |
| The checkout at `path`, and the agent runtime | `ssh mac 'cd /Users/me/src/watch && git status -sb && command -v claude'` |

Install `temet-work` on the other machine at the same build as the daemon ([Install](install.md)). The build is the commit the program was built from.

Sign the runtime in on the other machine. The daemon does not answer Claude Code's first-run prompt "Allow this read outside the working directories?", so on a new machine start `claude --permission-mode auto` once in a worktree and answer "Yes, and keep allowing". An unattended agent stops at that prompt on its first read outside the folder.

A person who also works on the other machine copies the daemon's `~/.config/temet-work/person-token`, mode 0600, to the same path there, to run person commands from it. Copy it only to machines where a person works.

## When a hop fails

A failed hop says which part of the connection failed, in one line: `could not connect` for ssh in either direction, `no answer within 60 s`, a line saying that `temet-work` is not on the other machine's PATH, or `no temet-work daemon answers at ...`, which means the daemon is not running there. A hop gives up after 10 seconds to connect and after 60 seconds in all. After `no answer within 60 s` the daemon may already have applied the command, so run `temet-work issue ISSUE` before sending it again.

[A checkout on another machine](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#a-checkout-on-another-machine) has the details, including how a daemon trusts a folder there. To reach the daemon over TCP on a private network instead of SSH, see [Reaching the daemon over TCP](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#reaching-the-daemon-over-tcp).
