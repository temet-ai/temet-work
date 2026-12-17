# Build gate

Agents that build and test at the same time can take a machine out of memory. The build gate
puts every heavy cargo build on a machine (check, clippy, build, test, nextest, bench, install)
through one limit: builds from scripts, from agents and from people's plain `cargo` alike.

## Install

From a checkout of temet-work, on each machine that runs agents:

```sh
scripts/build-gate/install           # again after pulling; --check reports what is out of date
```

It installs the gate as `~/.local/share/temet-work/build-gate.sh`, a `cargo` wrapper as
`~/.local/bin/cargo`, the same wrapper for each cargo plugin that compiles and is in
`~/.cargo/bin` (`cargo-nextest`, `cargo-insta`, `cargo-llvm-lines`, `cargo-sqlx`,
`cargo-zigbuild`), and on Linux the slices `build.slice`, `build-work.slice` and
`build-deploy.slice` in `~/.config/systemd/user`. `scripts/build-gate/test` checks the gate, the
wrappers and the installer in a scratch folder.

`~/.local/bin` has to come before `~/.cargo/bin` on PATH, and `~/.cargo/env` puts `~/.cargo/bin`
first wherever a shell sources it. On Linux the installer adds
`~/.config/environment.d/50-build-gate.conf`, so the services the user manager starts (terminal
multiplexers, agent daemons) and everything under them put `~/.local/bin` first. A service already
running keeps its PATH until it restarts. Shells read their own startup files as well: put
`~/.local/bin` first at the end of `~/.zshenv` and `~/.profile`. The installer warns when the
shell it runs in has them the wrong way round.

## How it works

- **Work builds** take one of `BUILD_GATE_SLOTS` slots: one per 16 GB of memory, 1 to 4. A
  running deploy build counts as one. A work build waits while every slot is taken, and it
  waits to start while available memory is under the floor, for at most ten minutes. A waiting
  build names the builds it waits for, and waiting builds start in the order they came.
- **Deploy builds** have a slot of their own, so they never wait for work builds, only for
  another deploy build. A script marks a build as one with `heavy_build_run deploy <command>`,
  or with `BUILD_GATE_CLASS=deploy` in the environment.
- **On Linux**, work builds run in `build-work.slice` and deploy builds in `build-deploy.slice`.
  While any build runs, the gate sets `build-work.slice`'s `MemoryHigh` so that available memory
  stays above the floor (`BUILD_GATE_FLOOR_MB`, a twentieth of memory and at least 2048 MB).
  Work builds are reclaimed and throttled first, and a deploy build is never squeezed.
- Each build runs at nice 19 (deploy builds at nice 10) on at most half the processors
  (`BUILD_GATE_JOBS`, else `CARGO_BUILD_JOBS`).
- A slot is a `flock` lock in `~/.cache/temet-work/build-gate`, so a build that dies frees its
  slot. A cargo started inside a build that holds a slot runs without taking another.

## Using it from a build script

```sh
source "$HOME/.local/share/temet-work/build-gate.sh"
heavy_build_run work cargo test -p my-crate     # or: heavy_build_run deploy cargo build --release
```

A script that also runs where the gate is not installed checks for the file first and runs
the command as it is when the file is missing.

`BUILD_GATE=off` starts a build at once: it takes no slot, does not wait for memory and has no cap
on processors. It still runs at low priority, in its slice and under the memory governor, so it
gives way to the desktop and the sessions like any other build. `BUILD_GATE_SLICE=` (empty) turns
the scopes and the memory governor off.

## What it does not cover

- Cargo started by absolute path (`~/.cargo/bin/cargo`), or from a shell whose PATH has
  `~/.cargo/bin` first.
- `cargo run` and `cargo doc`, and plugins other than the five above.
- Memory that is not a cargo build: agent sessions themselves, frontend and browser tests,
  containers, and a test suite's own processes once it runs.
- A deploy build that alone needs more memory than the machine has free above the floor: the
  gate never squeezes a deploy build.
