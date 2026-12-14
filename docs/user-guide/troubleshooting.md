# Troubleshooting

Start with these two:

```sh
temet-work health   # whether the daemon answers, and any problem it holds
temet-work check    # whether the machine file and each project's file are true of this machine
```

`temet-work status` lists the daemon's open problems under Problems.

## When `temet-work check` exits 1

Read the lines under `Not true of this machine:`. Fix each problem and rerun
`temet-work check` in the same shell, keeping `--config FILE` if you used it.
The command works while the daemon is stopped.

| Line | Next step |
|---|---|
| `Runner herdr: herdr-core did not answer` | Run `hc server start` and `hc server status`. If status still fails, [check the socket](#herdr-core-is-not-running). |
| `Runner tmux: tmux -V failed` | Install tmux. Check that `tmux -V` works on your `PATH`. |
| `GitHub token: missing` or `GitHub token: refused` | Set or replace `GITHUB_TOKEN` or `GH_TOKEN`. The first nonempty value wins. [Check the daemon's environment](#the-github-token-is-missing) too. |
| `GitHub token: rate limited` or `GitHub token: could not verify` | Wait for the rate limit to reset, or check network access and `GH_HOST` if verification failed. |
| `Sign-in claude: signed out` | Start `claude` and run `/login`. |
| `Sign-in codex: signed out` | Run `codex login`. |
| `Database: check [store] database` | Check the environment variable or file and [its permissions](#no-database-named). |
| `Database: cannot connect or read migrations` | Start PostgreSQL. Verify the address, credentials and database access in [setup](setup.md). |
| `Database: missing FILE` | Run the printed `temet-workd migrate --config PATH` command. |
| `Database: incompatible migration history` | Verify the machine file points to the intended database and use the build that applied its migrations. |

For a runtime that says `could not verify`, check its installation and follow the
same sign-in step. The command checks the current shell's login once per runtime.
For `verify sign-in manually on this machine`, open the runtime and check the active
account. For `verify the runner manually on this machine`, follow the extension's
instructions. These reminders do not cause exit 1.

Under `Readiness`, look for `Runner herdr: ready` or `Runner tmux: ready`,
`GitHub token: accepted` for GitHub projects, `Sign-in claude: signed in` or
`Sign-in codex: signed in` for the runtimes you use, and `Database: ready`.

## The daemon does not answer

```text
no temet-work daemon answers at PATH (...); it may be restarting: run the command again in a minute
```

The daemon is not running, or `temet-work` looks at another socket than the daemon's. Start it with `temet-workd`, or `systemctl --user start temet-workd.socket temet-workd.service` ([Set it up](setup.md)). `temet-work` looks at `$XDG_RUNTIME_DIR/temet-work/daemon.sock` unless `TEMET_WORK_SOCKET` names another socket. When `TEMET_WORK_DAEMON` is set in your shell, commands go to the daemon it names, over `ssh://` or `tcp://`; unset it to use the local one.

When the daemon keeps stopping, systemd stops restarting it after 5 starts in 10 minutes. `temet-work health` exits 1 then and names why its last start failed.

## No database named

```text
FILE has no [store] database, and the daemon keeps its state in PostgreSQL: for the default machine file run temet-work database start or ...
```

No database is selected. Run `temet-work database start`, or `temet-work database use URL` for a server you have, as [Set it up](setup.md) shows. A daemon with its own `--config FILE` needs `[store] database` in that file. Related messages:

- `[store] database names the variable NAME, which is not set`: the variable is not in the daemon's own environment. Under systemd, put it in the unit.
- `[store] database names PATH, which cannot be read`: the file is missing or unreadable.
- `PATH holds the database's password and can be read or changed by others than its user (mode NNNN): chmod 600 PATH`: run that command.

## A migration fails or is missing

The daemon applies the migrations the database lacks when it starts, and prints `temet-workd: applied the migrations ...`, so a new database needs nothing extra. When that fails, the daemon does not start and says:

```text
the database's migrations could not be applied: ...
```

It also refuses a database in which a migration was changed after it was applied, or sorts before one already applied, and names it. `temet-workd migrate` with the same `--config` runs the same step by hand and prints the error. Run `temet-work check` again after migrating.

## herdr-core is not running

```text
cannot reach herdr-core at PATH: ERROR
no herdr-core socket: set HC_TERMINAL_SOCKET or XDG_RUNTIME_DIR
```

The daemon reaches herdr-core at `HC_TERMINAL_SOCKET`, else at `$XDG_RUNTIME_DIR/herdr-core/default.sock`. Start herdr-core and check that `hc ls` answers. Under systemd the daemon has its own environment, so set the variable in the unit.

## An agent's runtime is not signed in

`temet-work check` names a runtime whose program is not on this machine's `PATH`:

```text
agent ID: its runtime RUNTIME's program PROGRAM does not run here: ...
```

Install the program. temet-work never signs in for you: run `claude`, `codex`, `gemini` or `opencode` once by hand and sign in.

An agent that is signed out stops at the runtime's sign-in screen. An agent that has never reported working is neither reminded nor replaced. After 30 minutes `status` lists it under Problems as `AGENT's terminal TERMINAL is idle and never reported working`, and `temet-work screen AGENT` shows what it waits on ([How an issue runs](how-an-issue-runs.md) has the reminder times for an agent that did work).

An `[[account]]` entry in the machine file gives an agent's runtime a sign-in folder of its own ([Accounts](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#accounts)). For one, `status` lists the account under Problems as `account NAME (RUNTIME on MACHINE): not signed in: ...`, and `check` says `account NAME: its folder FOLDER does not exist; sign in there first with its runtime's folder variable set to it`.

## The GitHub token is missing

The daemon reads the token from `GITHUB_TOKEN`, else `GH_TOKEN`, in its own environment; a variable in your shell profile does not reach a daemon that systemd starts. With no token, or one GitHub refuses, requests are denied and GitHub's own message appears in the problem. Set the variable where the daemon starts, such as an `Environment=` line in its unit, and restart it. When GitHub's rate limit holds the token, the problem reads `GitHub's rate limit on this token lifts at TIME (in N s); the request was not sent`, and the daemon sends nothing until then.

## An issue waits and nothing starts

`temet-work status` and `temet-work issue` say why, such as `no group authors watch's Next issues` or `no group refines watch's issues with no milestone`. The group's `does` lacks the work (`refine`, `author`, `review` or `arbitrate`), or its `milestones` do not list the issue's milestone ([Your first issue](first-issue.md)). Other causes are a held daemon (`temet-work resume`), a paused milestone, an issue blocked by another that is not done, and no free work folder.

## A command is refused

A person's command, such as `hold`, `overturn` or `move`, run from an agent's terminal is refused. Run it from a shell outside any agent's terminal. A command run by the wrong agent is refused with the command's owner named, as `plan for watch#12 is the refiner's: refiner-3 is working on it; you are author-2` ([Decisions and rules](decisions.md)).
