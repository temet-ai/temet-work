# Working on temet-work

temet-work is an autonomous agent run system to organize and work through major features and work. It works from plans, issues,
to coding and reviewing to merging and continuing with word.
and deployed code. How the code is divided and why: `docs/architecture.md`. Read it
before you change code.

## Commands

| What | Command |
|---|---|
| Name the folders a branch works in, before its first commit | `scripts/scope crates/<crate> ...` |
| Test the crate you changed, as you work | `cargo nextest run -p <crate>` |
| Lint and test what the branch changed, as CI does | `scripts/check-changed` (`--plan` says what it would run) |
| Check what `scripts/check-changed` picks, after changing it or the core's list in `Cargo.toml` | `scripts/test-check-changed` |
| Check the comments the branch adds to `.rs` files (`--staged` for the staged change) | `scripts/check-comments` |
| Check the Claude Code plugin in `plugin/` after changing it, its guide or a command it shows | `scripts/check-plugin` |
| Licences and advisories | `cargo deny check` |
| Check the desktop app, a workspace of its own in `app/` | `(cd app && cargo clippy --all-targets -- -D warnings && cargo nextest run)` |
| See what the desktop app draws, offscreen | `(cd app && cargo run --example shots --features shots -- target/shots)` |

Test the crate you changed as you work. CI runs `scripts/check-changed` on every pull
request and push to main, so a change that hits one crate runs that crate's checks: clippy
and tests for the crates it touches and the crates that depend on them. The root package
is the integration layer, which should be very small; on a pull request it is checked when
it or the core changed, and on main after every change that lands. The whole workspace and `cargo deny` run when a shared file changed
(the root `Cargo.toml`, `Cargo.lock`, `.cargo/`, `.config/`, CI). CI builds with
`--locked`, so commit a `Cargo.lock` that changed.

A change to `.md` files or `docs/` alone needs no pull request: commit it to main and
push, using the admin bypass when the prepared main ruleset is active. CI does not
run for that push; a docs-only pull request reports the `rust` job as skipped.

## Rules

- This repository has been public since its first commit, so no private material goes
  into it. Once per clone, in the main checkout, turn the hooks on and give each worktree
  its own config for `scripts/scope`: `git config core.hooksPath scripts/hooks` and
  `git config extensions.worktreeConfig true`.
- Test data uses made-up names, never a real organisation, person, project or ticket.
  Take them from Terry Pratchett's Discworld (`Sam Vimes`, `ankh-morpork/watch`,
  `WATCH-12`); hosts are `example.com` or `.invalid`.
- The core names no tool or service and does no I/O. A part depends on the core only; a
  service depends on the parts it serves only. Only a front end uses a UI library.
  `tests/parts.rs` checks each of these.
- Rust code has no `//` comments. A `///` or `//!` doc comment says what the item is or
  does now, in at most three lines. It gives no reasons, history, dates, people, issue or
  pull request numbers, or measurements: names, types and tests carry the meaning, and
  the commit message and pull request carry the why. A licence notice that ported code
  must keep, and a directive a tool reads, are the only exceptions. `scripts/check-comments`
  enforces this on the lines a change adds, in CI and in the pre-commit hook.
- A test that fails in a crate you did not touch means your change coupled the two. Fix
  the coupling; never re-record the other crate's snapshots.
- A test takes milliseconds. Over 2 s is flagged, over 20 s is killed, and a crate's suite
  over 15 s fails CI.
- A test runs once. Nothing runs a test or a suite again to shake out a flaky one: no
  retries in nextest or CI, no stress or repeat loops, no rerun until it passes. A flaky
  test is fixed, or disabled with `#[ignore]` and the reason, in the change that finds it.
- A loop, timer or event handler has a test that counts its calls through a fake.
- Every test costs its crate about 10 ms of the 15 s even when it does nothing, so the
  number of tests is kept down. A new check is an assertion in the existing test of
  that behaviour where one exists. Cases that differ only in their inputs are one test
  over a list of cases, whose failure names the case. A test shares its fixtures (a
  world, a git repository, a daemon) with the other tests of its file through helpers,
  and never writes out a fixture another test already builds. Merging tests, or
  deleting one whose every assertion another test makes, loses no check. A crate over
  the budget is brought back under it by combining tests, never by raising the limit.
- An issue is titled `type: description`, the type one of fix, feat, perf, refactor, docs, test and
  chore, and the description at most 80 characters that say what is wrong or missing. Its text opens
  with one sentence: what happens now, and what is expected instead. The daemon puts its number in, as
  `fix(812): the gate stays open after dusk`. A pull request and its commits take the issue's title.
- What review finds is fixed in the pull request under review, while the fix is cheap.
  Never file it as a new issue: issues filed on work just done keep the work from ever
  finishing.
- Nothing waits on a person. When a choice stops you, take the default you would defend,
  record it as a decision with your reason, and finish your step. Do not stop to ask for
  approval or wait for an answer.
- A real run goes on a second `temet-workd` started from your branch, with its own
  `--config`, `--log` and `TEMET_WORK_SOCKET`.
- After a rebase, push your own branch with `git push --force-with-lease`.
- A change to what temet-work stores or sends updates `docs/privacy.md` in the same
  commit.
