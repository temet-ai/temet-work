# Install

There is no release yet, so the only way to install it is to build it from the repository.

## Prerequisites

You need Rust 1.98 or later to build it. On the machine that runs it you also need:

- herdr-core (`hc`), a terminal server from [herdr.dev](https://herdr.dev), running: `hc ls` answers. Agents run in its terminals. Agents can run in tmux instead, with the `runner` setting described in [Agents in tmux](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#agents-in-tmux).
- A GitHub token in `GITHUB_TOKEN` or `GH_TOKEN`, or `glab` signed in to GitLab, for the code host. `temet-work add` also opens a pull request through `gh` or `glab`.
- An agent runtime, installed and signed in: `claude` (Claude Code), `codex`, `gemini` (Gemini CLI) or `opencode`. temet-work never signs in for you.
- A PostgreSQL 19 database for the daemon's state, or Docker, with which `scripts/postgres-server` starts one ([Set it up](setup.md)).

## Install the daemon and the command line

```sh
cargo install --git https://github.com/temet-ai/temet-work --locked --root ~/.local temet-work
```

This installs `temet-workd`, the daemon, and `temet-work`, its command line, into `~/.local/bin`, where the systemd unit that runs the daemon looks for it. Keep `~/.local/bin` on your `PATH`. Agents run `temet-work` to report each step, so it must be on the `PATH` their terminals get.

To check the install:

```sh
temet-work --version
temet-work parts
```

`parts` prints the parts compiled in, among them the runtimes (`claude`, `codex`, `gemini`, `opencode`) and the runners (`herdr`, `tmux`).

## Install the desktop app

The desktop window needs a checkout of the repository. From it:

```sh
scripts/install-app
```

It builds `temet-work-app` in release, installs it beside the daemon in `~/.local/bin`, and writes its launcher entry, `temet-work.desktop`, under `$XDG_DATA_HOME/applications`. Running `temet-work` with no arguments in a terminal at a desktop then opens the window.

## Limit builds on a busy machine

Agents building and testing at the same time can take a machine out of memory. `scripts/build-gate/install` puts every heavy cargo build on the machine through one limit. [Its README](https://github.com/temet-ai/temet-work/blob/main/scripts/build-gate/README.md) says how it works and how to check it.
