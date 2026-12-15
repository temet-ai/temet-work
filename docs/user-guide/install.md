# Install

Homebrew, mise and a build from source each install two programs: `temet-workd`, the daemon, and `temet-work`, its command line. The releases are for Linux (glibc 2.35 or later) and macOS, on arm64 and x64.

## Prerequisites

On the machine that runs it you need:

- herdr-core (`hc`), a terminal server from [herdr.dev](https://herdr.dev), running: `hc ls` answers. Agents run in its terminals. Agents can run in tmux instead, with the `runner` setting described in [Agents in tmux](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#agents-in-tmux).
- A GitHub token in `GITHUB_TOKEN` or `GH_TOKEN`, or `glab` signed in to GitLab, for the code host. `temet-work add` also opens a pull request through `gh` or `glab`.
- An agent runtime, installed and signed in: `claude` (Claude Code), `codex`, `gemini` (Gemini CLI) or `opencode`. temet-work never signs in for you.
- A PostgreSQL 19 database, or Bash, OpenSSL and access to a running Docker or Podman engine for `temet-work database start`.

## Install with Homebrew

```sh
brew install temet-ai/temet-work/temet-work
```

Give the full name. It picks this project's formula whatever else is called `temet-work`, and it needs no `brew trust` first.

## Install with mise

Put this in `~/.config/mise/config.toml`, or in the `mise.toml` of one folder:

```toml
[tools]
"github:temet-ai/temet-work" = { version = "latest", prerelease = true, minimum_release_age = "0s" }
```

Then run:

```sh
mise install
```

`prerelease = true` lets `latest` find an alpha release, and `minimum_release_age = "0s"` installs a release on the day it comes out. In a folder's `mise.toml`, run `mise trust` first.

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

Both programs print the same version and build. Agents run `temet-work` to report each step, so it must be on the `PATH` their terminals get. `parts` prints the parts compiled in, among them the runtimes (`claude`, `codex`, `gemini`, `opencode`) and the runners (`herdr`, `tmux`).

With both programs installed, run `temet-work database start` for a local server or `temet-work database use "$DATABASE_URL"` for an existing one. Check the selection with `temet-work database status` and apply migrations with `temet-workd migrate`. These steps need no checkout. See [Set it up](setup.md).

The systemd unit in [`scripts/systemd`](https://github.com/temet-ai/temet-work/tree/main/scripts/systemd) runs `~/.local/bin/temet-workd`, where a build from source puts it. After installing with Homebrew or mise, set the unit's `ExecStart` to the path that `command -v temet-workd` prints. A path from mise names the version, so change it after each upgrade.

## Install the desktop app

The desktop window needs a checkout of the repository. From it:

```sh
scripts/install-app
```

It builds `temet-work-app` in release, installs it beside the daemon in `~/.local/bin`, and writes its launcher entry, `temet-work.desktop`, under `$XDG_DATA_HOME/applications`. Running `temet-work` with no arguments in a terminal at a desktop then opens the window.

## Limit builds on a busy machine

Agents building and testing at the same time can take a machine out of memory. `scripts/build-gate/install` puts every heavy cargo build on the machine through one limit. [Its README](https://github.com/temet-ai/temet-work/blob/main/scripts/build-gate/README.md) says how it works and how to check it.
