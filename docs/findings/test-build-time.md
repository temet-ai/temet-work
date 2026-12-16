# Build time of the tests

The Tests step in CI is meant to take at most 300 s, and each crate's tests at most 15 s. This page
says where the time goes, what was changed and what has not been measured.

## Optimisation level of the core's crates

The six core crates were compiled at optimisation level 1 for tests, from when they were one crate
whose tests went over 15 s in CI without it. They are now at level 0, and the root package stays at
level 1.

### In CI

Two runs on GitHub's slower machines, where the `runner` crate's tests take 10 to 11 s. Both had
every third-party crate in the cache and compiled the same 32 packages of this repository.

| | Core crates at level 1 (run 49831453131) | Core crates at level 0 (run 49834926537) |
|---|---|---|
| Tests step | 630 s | 277 s |
| of which compiling | 593 s | 235 s |
| `runner`'s tests | 10.53 s | 10.22 s |
| Root package's tests | 13.18 s | 17.18 s |
| Tests run, each once | 1,713 passed, 8 skipped | 1,713 passed, 8 skipped |

The step is under 300 s. The root package's tests went over their 15 s, and the budget check failed
the second run. An earlier run at level 1 took 14.98 s for the same tests, so about 2 s of the
difference between two runs can come from the machine.

### On a laptop

Both settings were built once with 4 jobs, no incremental compilation and no compiler cache. The
third-party crates were already built. The tests that make databases on the shared test server were
left out.

| | Core crates at level 1 | Core crates at level 0 |
|---|---|---|
| Build of every test in the workspace | 271 s | 115 s |
| Compile time summed over the jobs | 845 s | 382 s |
| of which the six core crates | 573 s | 93 s |
| Jobs busy on average, of 4 | 3.3 | 3.6 |
| Tests run, each once | 1,672 passed | 1,672 passed |
| Root package's tests | 22.3 s | 24.7 s |
| `runner`'s tests | 21.3 s | 21.2 s |
| `codehost`'s tests | 11.3 s | 11.4 s |
| Slowest of the six core crates' tests | 1.4 s | 2.4 s |

## The root package's tests

The times are from the three CI runs above, the 14.98 s one first. The causes were found by reading
the code.

| Test | Seconds in the three runs | What it spent time on | What changed |
|---|---|---|---|
| `web`, the daemon with and without a page | 0.67, 0.64, 0.64 | It started two daemons at once on one database. A daemon that finds another applying migrations looks again after 500 ms. | The first daemon is checked and stopped before the second starts. |
| `database`, three tests | 0.89, 0.64, 2.00 | Each made and dropped a database of its own. | One test runs the same checks on one database. |
| Every test with a database | not measured apart | PostgreSQL waits 100 ms before it looks again when a database being dropped still has a connection. | The helper ends the connections and waits for them to close, looking every 5 ms, before it drops the database. |
| `eval_cases` | 0.82, 0.55, 1.11 | Git wrote its repositories to the runner's disk. | The repositories are in memory (`/dev/shm`) where a folder can be made there, else in `/tmp`. |
| `replay`, two tests | 1.24, 1.04, 0.97 | The same, and a database made only so that its template existed. | The folders are in memory, and only the template is made. |
| `quiet_hour` | 0.49, 0.48, 0.43 | The fake servers sent an event in several small writes, which TCP can hold until the last one is acknowledged. | The fake servers turn that delay off. |
| `cli`, the example runner | part of 0.74, 0.81, 0.74 | The example waited 100 ms for what was typed to come back, each time. | It answers once every line sent is back, and waits 100 ms at most. |
| `web`, the health route | 0.21, 0.22, 0.22 | The test's limit for a store that never answers was 200 ms. | The limit is 100 ms. |
| `parts` | 0.24, 0.22, 0.42 | Nearly every check read the workspace's manifests again, and four read its sources again. | Each file is read once. |
| Command line, MCP and machine file | 19 tests of about 0.01 each | Each test is a process of its own. | One test for each of the three, which names every case that failed. |

Programs do not run from the folders in memory, as some machines forbid it there. A test that
starts a script it wrote keeps it in `/tmp` or the build folder.

### In CI after these changes

Run 49840878859 was on a slower machine than the run before it, by the time of `runner`'s tests.

| | Before (run 49834926537) | After (run 49840878859) |
|---|---|---|
| Tests step | 277 s | 324 s |
| of which compiling | 235 s | 280 s |
| `runner`'s tests | 10.22 s | 12.94 s |
| Root package's tests | 17.18 s | 16.41 s |
| Tests of the root package | 144 | 126 |
| Tests run, each once | 1,713 passed, 8 skipped | 1,695 passed, 8 skipped |

There are 18 tests fewer because they were combined into others, which run the same checks as named
cases. The root package is still over its 15 s, and on this machine the step is over its 300 s.
`database` went from 2.00 s to 0.65 s, `eval_cases` from 1.11 s to 0.54 s and `web` from 1.17 s to
0.75 s, while `daemon` went from 3.92 s to 4.26 s.

## Fewer test programs in the root package

Each `.rs` file directly under `tests/` is a program, compiled and linked on its own. There were 30
and there are now 12: 23 of them became five programs, with each old file a module. Every test
function is kept, and its name now starts with its module's name, as in `settings::each_setting_…`.

| Program | Modules | What they share | Compile time of the separate programs on the laptop |
|---|---|---|---|
| `daemon_loop` | `eval_cases`, `saves`, `shared`, `writer` | They run the daemon's loop in the test's process. | 19.9 s |
| `configuration` | `cases`, `codehosts`, `documented_example`, `extensions`, `mix`, `own_files`, `settings`, `starts` | They read temet-work's files and records, or check the parts a configuration gives. | 7.0 s |
| `fake_services` | `mirror`, `notify`, `stage_check` | They run parts on a host with the outside service faked. | 4.1 s |
| `command_line` | `agent_usage`, `brief_print`, `cli`, `corpus`, `trust_folder` | They check what one command prints and does. | 3.9 s |
| `database` | its own test, `old_shape`, `start` | They use the same database and start helpers, and the same nextest group, `postgres-server`. | 3.2 s |

`onboard` stays a program of its own because `.config/nextest.toml` puts the whole program in the
group of tests that run git. `saves` makes a database and was not in the `postgres-server` group
before, so it is kept out of the `database` program. nextest still runs each test in a process of
its own.

## What is not known

- What the five grouped programs save, which has not been timed. The 23 programs they replace took
  38 s of compile time summed over the jobs on the laptop, and the smallest took about 0.35 s each.
  The Tests step will gain less than the summed time does, because the root library's own tests
  compile from second 29 to second 97 of a build whose last compile ended at second 106, and
  grouping leaves that compile as it is.
- How much of the 4 s between the two runs is the core's optimisation level. Tests that only compute
  went up (`mirror` from 0.17 s to 0.41 s), and so did tests that mostly start programs and wait on
  the database.
- How often a dropped database paid PostgreSQL's 100 ms. That wait is known from how PostgreSQL
  drops a database, and was not timed here.

If the root package is still over, the next thing to look at is `temet-work-model` at level 1: it
holds the types whose reading and writing as JSON is compiled into it, and it costs about 75 s of
compile time summed over the jobs, which the step has little room for.

## What takes the time now

Compile time on the laptop, before the changes to the tests and their grouping:

| Package | Compile time summed over the jobs |
|---|---|
| The root package, 38 programs and libraries | 199 s |
| The six core crates | 93 s |
| Every other crate | 91 s |

In the root package, its library is compiled once for its users (44 s) and once with its own tests
(68 s). The `daemon` test program takes 21 s, and the other test programs up to 7 s each. The
library has to be finished before any of those programs can start. Moving a part of the root library
into a crate of its own would let that part compile beside the rest. Which part can move has not been
worked out.
