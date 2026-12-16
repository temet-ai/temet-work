# Build time of the tests

The Tests step in CI is meant to take at most 300 s. Nearly all of it is compiling: 609 s of the
647 s in the last run before this change. This page says where the time goes, what was changed and
what is not known yet.

## Optimisation level of the core's crates

The six core crates were compiled at optimisation level 1 for tests, from when they were one crate
whose tests went over 15 s in CI without it. Both settings were built once on a laptop with
4 jobs, no incremental compilation and no compiler cache. The third-party crates were already built.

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

The tests that make databases on the shared test server were left out of both runs. The core's
crates are now at level 0. The root package stays at level 1.

## What is not known

- The time in CI. If its build shrinks as the laptop's did, 609 s becomes about 260 s and the step
  about 300 s, which is at the limit. That run had part of its cache, so some of its 609 s went on
  third-party crates, which this change does not make faster.
- Whether the root package's tests stay under 15 s in CI, where they took 14.2 s before. They were
  2.4 s slower on the laptop, but that includes tests which wait on timeouts and on starting
  programs, and the processor time was not measured.

If the root package goes over, set `temet-work-model` back to level 1 first: it holds the types
whose reading and writing as JSON is compiled into it, and it costs about 75 s of compile time
summed over the jobs.

## What takes the time now

| Package | Compile time summed over the jobs |
|---|---|
| The root package, 38 programs and libraries | 199 s |
| The six core crates | 93 s |
| Every other crate | 91 s |

In the root package, its library is compiled once for its users (44 s) and once with its own tests
(68 s). The `daemon` test program takes 21 s, and the other test programs up to 7 s each. The
library has to be finished before any of those programs can start. Two changes would shorten this
without dropping a test:

1. Group the small test programs under `tests/` into fewer, so that each does not compile the shared
   helpers and link the whole program again. The groups in `.config/nextest.toml` name some of them
   and would change with them.
2. Move a part of the root library into a crate of its own, so that it compiles beside the rest.
   Which part can move has not been worked out.
