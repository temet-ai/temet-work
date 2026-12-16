# Troubleshooting

Start with these two:

```sh
temet-work health   # whether the daemon answers, and any problem it holds
temet-work check    # whether the machine file and each project's file are true of this machine
```

`temet-work status` lists the daemon's open problems under Problems.

## `temet-work`, `temet-workd` or `hc` is not found

herdr-core's installer and a build from source put their programs in `~/.local/bin`, and mise puts its own in `~/.local/share/mise/shims`. Add both to your `PATH`, or read the file that [Set it up](setup.md#1-install-what-temet-work-needs) writes:

```sh
. ~/.config/temet-work/env.sh
```

`command -v temet-work` shows which copy runs. When `temet-work --version` and `temet-workd --version` print different builds, an older copy comes first on the `PATH`.

If `brew` cannot find the formula, give its full name, `brew install temet-ai/temet-work/temet-work`, or [install with mise](install.md#install-with-mise), which works on a Mac too. If `mise install` finds no version, check that the line in its `config.toml` has `prerelease = true` and `minimum_release_age = "0s"` ([Install](install.md#install-with-mise)).

## When `temet-work check` exits 2

```text
FILE: No such file or directory (os error 2)
```

There is no machine file yet. `temet-work add` writes it ([Set it up](setup.md#5-add-the-project)). For another message, correct the machine file or the command line as it says.

## When `temet-work check` exits 1

Read the lines under `Not true of this machine:`. Fix each problem and rerun
`temet-work check` in the same shell, keeping `--config FILE` if you used it.
The command works while the daemon is stopped.

| Line | Next step |
|---|---|
| `Runner herdr: herdr-core did not answer` | Run `hc server start` and `hc ls`. If `hc ls` answers, [tell temet-work where the socket is](#herdr-core-is-not-running). |
| `Runner tmux: tmux -V failed` | Install tmux. Check that `tmux -V` works on your `PATH`. |
| `GitHub token: missing` or `GitHub token: refused` | Set or replace `GITHUB_TOKEN` or `GH_TOKEN`. The first nonempty value wins. [Check the daemon's environment](#the-github-token-is-missing) too. |
| `GitHub token: rate limited` or `GitHub token: could not verify` | Wait for the rate limit to reset, or check network access and `GH_HOST` if verification failed. |
| `Sign-in claude: signed out` | The person who owns the account signs in: start `claude` and run `/login`. |
| `Sign-in codex: signed out` | Run `codex login`. |
| `Database: check [store] database` | Check the environment variable or file and [its permissions](#no-database-is-started-or-selected). |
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

The daemon is not running, or `temet-work` looks at another socket than the daemon's. `hc read temet-workd` shows why a daemon started in a herdr-core terminal stopped. Start it again as you did before ([Run the daemon](install.md#run-the-daemon)).

When the daemon runs, compare PATH with the socket in its line `temet-workd: listening at ...`. Both programs use `$XDG_RUNTIME_DIR/temet-work/daemon.sock`, or `~/.local/state/temet-work/daemon.sock` when `XDG_RUNTIME_DIR` is not set, unless `TEMET_WORK_SOCKET` names another. They differ when only one of the two shells has one of these variables. When `TEMET_WORK_DAEMON` is set in your shell, commands go to the daemon it names, over `ssh://` or `tcp://`; unset it to use the local one.

When the daemon keeps stopping, systemd stops restarting it after 5 starts in 10 minutes. `temet-work health` exits 1 then and names why its last start failed.

### In the desktop app

The window says what is wrong and puts the action to take first. It also keeps trying on its own, at most 30 seconds apart, and keeps the last board on screen meanwhile. **Details** shows the socket, both builds and the exact problem.

- **Start daemon** starts the installed systemd service and waits up to a minute for the board. The daemon can then put agents on waiting issues, unless you left it held. It does not change what starts at login.
- **Try again** connects now instead of waiting for the next try.
- **Check setup** lists what this machine has: both programs, the machine file, the database, the service, and why the last start failed. Each missing part has its command to copy. The check installs and changes nothing.
- **Open the installed app** appears when another version of the app is installed, and the window says when that one matches the daemon. This window closes once the new one shows a board, and stays open when you have typed something that is not sent.

**Start daemon** needs the systemd units from [Run the daemon](install.md#run-the-daemon). Without them, as on a Mac, **Check setup** gives the command that starts the daemon. A window on a socket from `TEMET_WORK_SOCKET`, or on a daemon you added by name, offers **Try again** only.

`The daemon started again after this board was read, so nothing was sent` means that another run of the daemon took over the socket. The window connects again by itself. Check the new board, then repeat what you did.

`This result is from an earlier run of the daemon` means that a command did reach the last run, and the window followed a new one before it heard what came of it. The command may have been done. Check that run's work before you send it again.

`This daemon is too old to say which run it is` appears in a window you opened by name. The window shows that daemon's board and sends it nothing until it is updated.

### The daemon and the app are different builds

The desktop app still shows the board when the daemon sends kinds of item that the app does not know. A notice names what is left out. When the daemon is older, or sends a known item in another form, the app asks for the whole board instead, and some details and stage settings are missing until both are the same build.

`This app is older than the daemon and can't read every setting of this workflow` means that saving the issue's stages from this window would remove a setting. Nothing was sent, and your edit is still in the window. Update the app, then make the change there.

## No database is started or selected

| Message | Next step |
|---|---|
| `Cannot reach a container engine` | Start Docker or Podman, and check that `docker info` or `podman info` works without `sudo`. Without either, use a server with `temet-work database use`. |
| `Cannot start a new container` | Another program may have the port. Give a free one: `temet-work database start --port 5544`. |
| `NAME at HOST:PORT did not answer` | Check the address, the password and that the server runs. |
| `Kept the selection in FILE` | A database was already chosen, and it is still the one in use. Check it with `temet-work database status` before you migrate. `temet-work database use` replaces it. |

The daemon uses `--database` first, then `TEMET_WORK_DATABASE`, then `[store] database` in the machine file, then the saved choice, which only the standard machine file gets. `temet-work database status` reads the saved choice alone, so it can name another database than the daemon uses.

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

On a server of your own, the role must own the database, because the first migration adds the `pg_trgm` extension. The daemon also refuses a database in which a migration was changed after it was applied, or sorts before one already applied, and names it. `temet-workd migrate` with the same `--config` runs the same step by hand and prints the error. Run `temet-work check` again after migrating.

## herdr-core is not running

```text
cannot reach herdr-core at PATH: ERROR
no herdr-core socket: set HC_TERMINAL_SOCKET or XDG_RUNTIME_DIR
```

Start herdr-core with `hc server start` and check that `hc ls` answers. temet-work looks for it at `HC_TERMINAL_SOCKET`, else at `$XDG_RUNTIME_DIR/herdr-core/default.sock`. Where `XDG_RUNTIME_DIR` is not set, as on a Mac and in most containers, herdr-core listens under your home folder, so name its socket in the shell that runs `temet-work check` and the daemon:

```sh
export HC_TERMINAL_SOCKET="$HOME/.local/state/herdr-core/default/default.sock"
```

Under systemd the daemon has its own environment, so set the variable in the unit.

## An agent's runtime is not signed in

`temet-work check` names a runtime whose program is not on this machine's `PATH`:

```text
agent ID: its runtime RUNTIME's program PROGRAM does not run here: ...
```

Install the program. temet-work never signs in for you: run `claude`, `codex`, `gemini`, `opencode` or `agy` once by hand and sign in.

An agent that is signed out stops at the runtime's sign-in screen. An agent that has never reported working is neither reminded nor replaced. After 30 minutes `status` lists it under Problems as `AGENT's terminal TERMINAL is idle and never reported working`, and `temet-work screen AGENT` shows what it waits on ([How an issue runs](how-an-issue-runs.md) has the reminder times for an agent that did work).

An `[[account]]` entry in the machine file gives an agent's runtime a sign-in folder of its own ([Accounts](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#accounts)). For one, `status` lists the account under Problems as `account NAME (RUNTIME on MACHINE): not signed in: ...`, and `check` says `account NAME: its folder FOLDER does not exist; sign in there first with its runtime's folder variable set to it`.

## The GitHub token is missing

The daemon reads the token from `GITHUB_TOKEN`, else `GH_TOKEN`, in its own environment; a variable in your shell does not reach a daemon that systemd or `hc run` starts. With no token, or one GitHub refuses, requests are denied and GitHub's own message appears in the problem. Set the variable where the daemon starts, and restart it. Under systemd that is an `Environment=` line in its unit. The command in [Set it up](setup.md#7-start-the-daemon-held) reads `~/.config/temet-work/env.sh`, which takes the token from `gh auth token`, so sign in with `gh auth login` first. When GitHub's rate limit holds the token, the problem reads `GitHub's rate limit on this token lifts at TIME (in N s); the request was not sent`, and the daemon sends nothing until then.

## An issue waits and nothing starts

`temet-work status` and `temet-work issue` say why, such as `no group authors watch's Next issues` or `no group refines watch's issues with no milestone`. The group's `does` lacks the work (`refine`, `author`, `review` or `arbitrate`), or its `milestones` do not list the issue's milestone ([Your first issue](first-issue.md)). Other causes are a held daemon (`temet-work resume`), a paused milestone, an issue blocked by another that is not done, and no free work folder.

## A command is refused

A person's command, such as `hold`, `resume`, `overturn` or `move`, run from an agent's terminal is refused. Run it yourself, from a terminal outside any agent's.

`add_project is a person's command and the request carries no person token` means that an agent ran `temet-work add` while the daemon was running. Run the same command yourself in a terminal. On a new machine, the agent adds the project before it starts the daemon ([Set it up](setup.md#5-add-the-project)). A command run by the wrong agent is refused with the command's owner named, as `plan for watch#12 is the refiner's: refiner-3 is working on it; you are author-2` ([Decisions and rules](decisions.md)).
