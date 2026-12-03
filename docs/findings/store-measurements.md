---
session_id:
  - a7f1f04d-40ba-4cbb-a57d-a171cbe9affa
---

# Measurements of the PostgreSQL store

These are the numbers the second step of temet-work#312 asked for before any daemon moves to
the database. They were taken on 2 December 2026 with
`crates/services/postgres/examples/measure.rs`. That program makes a database of its own on
a test server, runs the measurements and drops the database afterwards.

The figures that decide the issue's marks were taken on omit, the machine the daemon runs on,
with the program built there from this branch and run against a test server on the same
machine (`scripts/postgres-server temet-work-test-pg 5433 --trust`, PostgreSQL 19 in Docker,
flushing every commit to disk as a real server does). Earlier figures, taken from the Mac
against a test server on the Mac and against one on omit over the home network (a ping takes
about 3.8 ms), are kept further down. The live daemon and the other containers on omit were
not touched. The test container, its volume and the build were removed after the runs.

The load was measured on omit's event log, which held 10,186 events, read in place on omit and
copied to the Mac for the runs from there. Only the timings were kept. No line of the log went
into this repository, and the copy on the Mac was deleted.

## The notification lock is under its mark once commits notify afterwards

The issue's mark was that, with eight writers committing at once, the wait on the lock
PostgreSQL takes to queue each commit's notifications stays under 5 ms at the 99th
percentile. That wait cannot be read directly, so the program measures it as a difference.
Eight writers commit with their notifications sent, and the same eight writers commit with a
function named `pg_notify` that does nothing put ahead of PostgreSQL's own on their
connections only. Each writer commits a batch on an issue of its own, so the writers share no
row and wait on each other only for that lock. The two ways take turns in 8 rounds of 125
commits per writer, each round's order the reverse of the last, so each way gets 8,000
commits. Taking turns matters: when the two ran one after the other, whichever ran later was
slower at the 99th percentile, because the tables and the rows' old versions grow as the runs
go on.

PostgreSQL holds the lock from the moment it queues a transaction's notifications until that
transaction has committed, and committing includes the flush to disk. So in the first version
of the commit, where the commit statement sent its own notifications, each writer waited out
the others' flushes. Measured on omit, with that version rebuilt for the purpose:

| Eight writers on omit, 8,000 commits each way | Median ms | 99th percentile ms |
|---|---|---|
| Notified inside the commit, run 1 | 25.21 | 48.37 |
| Notifications sent nowhere, run 1 | 6.32 | 16.48 |
| Notified inside the commit, run 2 | 25.21 | 47.09 |
| Notifications sent nowhere, run 2 | 6.35 | 19.46 |
| Notified inside the commit, run 3 | 25.23 | 51.34 |
| Notifications sent nowhere, run 3 | 6.33 | 15.87 |

That is a wait of 18.9 ms at the median and 28 to 35 ms at the 99th percentile, so the mark
was missed. The step therefore takes the fallback the issue names. The commit statement now
returns one notification per stream, and the store sends them after the commit, in a short
transaction of their own with `synchronous_commit` off (`sql/notify.sql`). That transaction
holds the lock only while its commit is made in memory. A daemon that stops between the two
statements has kept its batches but notified no one. A follower that missed the notification
reads those events from its cursor when it hears the next one.

Measured on omit the same way, with the branch as pushed:

| Eight writers on omit, 8,000 commits each way | Median ms | 99th percentile ms | Wait at the median ms | Wait at the 99th percentile ms |
|---|---|---|---|---|
| Run 1, notified afterwards / sent nowhere | 6.36 / 6.34 | 12.39 / 12.39 | 0.02 | 0.00 |
| Run 2 | 6.40 / 6.39 | 13.64 / 15.28 | 0.01 | −1.64 |
| Run 3 | 6.35 / 6.40 | 15.08 / 12.89 | −0.04 | 2.19 |
| Run 4 | 6.39 / 6.33 | 16.98 / 15.16 | 0.06 | 1.82 |
| Run 5 | 6.32 / 6.31 | 17.53 / 14.57 | 0.01 | 2.96 |
| Run 6 | 6.28 / 6.35 | 15.09 / 15.26 | −0.07 | −0.17 |

The wait at the 99th percentile is between −1.64 and 2.96 ms in every run, under the 5 ms
mark. A negative figure means the run with notifications happened to be the faster one: the
99th percentile of 8,000 commits moves by about 3 ms from run to run, so a wait this small is
within that spread. At the median the two ways differ by less than 0.1 ms.

One writer alone, on omit with the branch as pushed, took 4.19 to 4.30 ms a commit at the
median and 7.12 to 7.40 ms at the 99th percentile, over six runs of 500 commits. With the
notifications inside the commit it took 3.95 to 4.02 ms at the median and 6.77 to 8.78 ms at
the 99th percentile, over three runs. So the extra statement costs one writer about 0.25 ms a
commit. Measured with pgbench through the local socket, the notify statement alone takes
0.062 ms, and a one-row write that waits for its flush to disk takes 2.3 ms.

## Commits, loads and rewrites

On omit, against the local test server, with the branch as pushed:

| What | Median ms | 99th percentile ms |
|---|---|---|
| Commit of one batch (one event and the issue it changed), one writer, 500 commits | 4.16 | 6.64 |
| Replay of the log's 10,186 events, as a daemon starts today, 5 replays | 1,337 | 1,492 |
| Import of the log (10,186 events and 1,352 objects), once | 450 | |
| Load of the imported store and the world built from it, 10 loads | 10.17 | 12.17 |
| Commit that rewrites the largest issue row (1,561 bytes stored), 200 commits | 4.34 | 7.17 |

A daemon on omit that loads from the database starts about 130 times faster than one that
replays the log. The largest issue row is 1.5 KB, and a commit that rewrites it takes the same
time as any other commit, so keeping each issue's body in one JSON row costs nothing
measurable at this size.

## Earlier figures, from the Mac

These runs came first and led to the fallback. Each way ran once, one after the other, so they
carry the order effect described above. On the Mac, Docker's flushes to disk take almost no
time, so the lock wait did not show there. Over the network to omit, every commit carries
several 3.8 ms round trips, which hide a wait of a few milliseconds at the 99th percentile.

| Eight writers, one batch each commit | Median ms | 99th percentile ms |
|---|---|---|
| Mac, notified inside the commit | 1.80 to 1.95 | 4.70 to 5.50 |
| Mac, notifications sent nowhere | 1.57 | 4.23 |
| Mac, notified afterwards | 2.26 to 2.27 | 4.01 to 4.51 |
| Mac, notified afterwards, notifications sent nowhere | 2.26 | 4.22 |
| omit over the network, notified inside the commit | 25.30 to 25.33 | 53.93 to 64.00 |
| omit over the network, notifications sent nowhere | 14.64 | 61.16 |
| omit over the network, notified afterwards | 23.50 to 23.71 | 71.93 to 92.21 |
| omit over the network, notified afterwards, notifications sent nowhere | 23.88 | 55.12 |

| What, notified afterwards | Mac median ms | Mac 99th ms | omit over the network median ms | omit over the network 99th ms |
|---|---|---|---|---|
| Commit of one batch, one writer, 500 commits | 1.52 | 2.16 | 20.46 | 80.78 |
| Replay of the log's 10,186 events | 978 | 997 | 964 | 977 |
| Import of the log, once | 221 | | 964 | |
| Load of the imported store and the world built from it | 7.69 | 9.55 | 41.64 | 247.04 |
| Commit that rewrites the largest issue row | 0.98 | 1.66 | 20.47 | 36.28 |

## The postgres crate's tests

The crate's 17 tests add up to 2.1 s on the Mac from a test server just started, and 2.0 s
once its template exists, against the 10 s a suite may take. Of that, 1 s is the test in which
a migration waits on a held lock and gives up after its 1 s lock timeout. Each test copies a
database of its own from a template that the first test makes from the migrations, in about
30 ms.

The first run of the whole workspace's check from a cold server added up to 12.6 s for this
crate, because its tests ran side by side. A reader waits for every older transaction on the
server, in any database, so each test waited out the others' transactions and the template.
They now run one at a time (`.config/nextest.toml`). `scripts/test-postgres` also starts the
test server with flushing to disk switched off, since its databases live for one test, so the
measurements above need a server started without `--no-flush`.
