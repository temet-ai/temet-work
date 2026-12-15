# Install

Homebrew, mise and a build from source each install two programs: `temet-workd`, the daemon, and `temet-work`, its command line. The releases are for Linux (glibc 2.35 or later) and macOS, on arm64 and x64.

To have your own coding agent install and set it up, paste the line at the top of [Set it up](setup.md) into it.

## Prerequisites

On the machine that runs it you need:

- herdr-core (`hc`), a terminal server from [herdr.dev](https://herdr.dev), running: `hc ls` answers. Install it with `curl -fsSL https://releases.herdr.dev/core/install.sh | sh` and start it with `hc server start`. Agents run in its terminals. On a Mac, and wherever `XDG_RUNTIME_DIR` is not set, also [tell temet-work where its socket is](troubleshooting.md#herdr-core-is-not-running). Agents can run in tmux instead, with the `runner` setting described in [Agents in tmux](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#agents-in-tmux).
- For GitHub, a token in `GITHUB_TOKEN` or `GH_TOKEN`, and `gh` signed in, through which `temet-work add` opens a pull request. `export GITHUB_TOKEN="$(gh auth token)"` uses the sign-in of `gh` for both. For GitLab, `glab` signed in.
- An agent runtime, installed and signed in: `claude` (Claude Code), `codex`, `gemini` (Gemini CLI), `opencode` or `agy` (Antigravity CLI). temet-work never signs in for you.
- A PostgreSQL 19 database, or Bash, OpenSSL and access to a running Docker or Podman engine for `temet-work database start`.

## Install with Homebrew

```sh
brew install temet-ai/temet-work/temet-work
```

Give the full name. It picks this project's formula whatever else is called `temet-work`, and it needs no `brew trust` first.

## Install with mise

If `mise --version` fails, install [mise](https://mise.jdx.dev) with `curl -fsSL https://mise.run | sh`. Put this in `~/.config/mise/config.toml`, or in the `mise.toml` of one folder:

```toml
[tools]
"github:temet-ai/temet-work" = { version = "latest", prerelease = true, minimum_release_age = "0s" }
```

Then run:

```sh
mise install
```

`prerelease = true` lets `latest` find an alpha release, and `minimum_release_age = "0s"` installs a release on the day it comes out. In a folder's `mise.toml`, run `mise trust` first.

Put mise's programs on your `PATH` with `export PATH="$HOME/.local/share/mise/shims:$PATH"`, or [activate mise](https://mise.jdx.dev/getting-started.html) in your shell.

## Build from source

You need Rust 1.98 or later.

```sh
cargo install --git https://github.com/temet-ai/temet-work --locked --root ~/.local temet-work
```

This installs both programs into `~/.local/bin`. Keep it on your `PATH`.

## Check the install

```sh
temet-work --version
temet-workd --version
temet-work parts
```

Both programs print the same version and build. Agents run `temet-work` to report each step, so it must be on the `PATH` their terminals get. `parts` prints the parts compiled in, among them the runtimes (`claude`, `codex`, `gemini`, `opencode`, `agy`) and the runners (`herdr`, `tmux`).

Next, choose the database, add a project and start the daemon, as [Set it up](setup.md) says. None of that needs a checkout of temet-work.

## Run the daemon

Start the daemon after `temet-work add` and after `temet-work check` exits 0 ([Set it up](setup.md#7-start-the-daemon-held)). With `--hold` it takes no issue until you run `temet-work resume`.

In a herdr-core terminal it keeps running after you close your own terminal, and `hc read temet-workd` prints what it wrote. The terminal has herdr-core's variables and not those of your shell, so this reads them from the file that [Set it up](setup.md#1-install-what-temet-work-needs) writes:

```sh
hc run --bg --name temet-workd --outlive-parent sh -c '. "$HOME/.config/temet-work/env.sh"; exec "$(command -v temet-workd)" --hold'
```

You can also run it in a terminal of its own:

```sh
temet-workd --hold
```

Ctrl-C stops it there. The agents it started keep running in their terminals.

Either way it needs the same `PATH`, `GITHUB_TOKEN` and `HC_TERMINAL_SOCKET` as `temet-work check`, and you start it again after the machine restarts.

On Linux, systemd can start it with your login, and again when anything asks for it. From a checkout, `scripts/install-daemon` builds and installs both programs, applies the migrations, installs the units into `~/.config/systemd/user`, restarts the service and waits up to a minute for `temet-work health` to pass. It exits 1 with the service's last log lines when the daemon is not up and healthy by then. With the units already in place, this turns them on:

```sh
systemctl --user enable --now temet-workd.socket temet-workd.service
```

The units in [`scripts/systemd`](https://github.com/temet-ai/temet-work/tree/main/scripts/systemd) differ from the commands above:

- The service runs `~/.local/bin/temet-workd`, where a build from source puts it. After installing with Homebrew or mise, set `ExecStart` to the program's own path: what `command -v temet-workd` prints for Homebrew, and what `mise which temet-workd` prints for mise. The path from mise names the version, so change it after each upgrade.
- The service starts without `--hold`, so it takes issues as soon as you enable it. List the milestones you want first ([Your first issue](first-issue.md)), or add `--hold` to `ExecStart` and remove it after `temet-work resume`.
- The service has an environment of its own. Set the GitHub token and `PATH` in the unit.

The socket unit holds the socket, so a request from `temet-work`, the desktop app or an agent starts a daemon that is not running. [Holding and stopping](holding-and-stopping.md) explains how to stop it for good, and [Running the daemon](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#running-the-daemon) has the restart rules.

To see which program answers `temet-work status`, print the path and the version of the running daemon:

```sh
daemon=$(ps -ww -o args= -p "$(pgrep -n -x temet-workd)" | cut -d ' ' -f 1)
realpath "$daemon"
"$daemon" --version
```

Each daemon prints `temet-workd: listening at` and its socket when it starts. When more than one runs, this shows the newest, and the one that answers is the one whose socket `temet-work` uses ([The daemon does not answer](troubleshooting.md#the-daemon-does-not-answer)).

## Install the desktop app

The desktop window needs a checkout of the repository. From it:

```sh
scripts/install-app
```

It builds `temet-work-app` in release, installs it beside the daemon in `~/.local/bin`, and writes its launcher entry, `temet-work.desktop`, under `$XDG_DATA_HOME/applications`. Running `temet-work` with no arguments in a terminal at a desktop then opens the window.

## Limit builds on a busy machine

Agents building and testing at the same time can take a machine out of memory. `scripts/build-gate/install` puts every heavy cargo build on the machine through one limit. [Its README](https://github.com/temet-ai/temet-work/blob/main/scripts/build-gate/README.md) says how it works and how to check it.
