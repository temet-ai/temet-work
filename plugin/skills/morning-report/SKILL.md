---
name: morning-report
description: Reports what merged, what failed and what waits on a person in a temet-work project since the last report, and changes nothing. Use for a scheduled morning report or when a person asks what happened in a project or what needs them.
---

# Morning report

Write one short report of a project. Every command here only reads.

The project is `$TEMET_WORK_PROJECT` in a scheduled run. Otherwise ask for its id when the request does not name it.

## The time it covers

In a scheduled run, the file named by `$TEMET_WORK_CHANGES` holds every change since the last report, one JSON object on each line. It marks a gap where changes are missing. Read that file and skip the `changes` command.

Otherwise ask which time to cover, or take the last 24 hours. Read the changes a page at a time. `at_ms` is each change's time, and `next` is the id to continue after:

```sh
temet-work changes watch
temet-work changes watch --after d-100
```

Stop when `next` is null. If a page gives the same `next` as the one before it, stop and say that the changes were not read to the end.

## Steps

1. Read the state, the notices, the merges and the pull requests, each once:

   ```sh
   temet-work status
   temet-work notices
   temet-work merged watch
   temet-work pulls watch
   ```

   `status` and `notices` cover every project. Keep only this project's lines.

2. Write three parts and leave out an empty one:

   - **Merged**: each pull request merged in that time, once, with its number, its title and the issue it belongs to. `temet-work merged` lists the merges temet-work made, with their time in `at_ms`, and the `merged` changes hold the others. `pulls` gives the titles of the last seven days.
   - **Failed**: each failed check that has not passed since, and each failed start or schedule run in `notices`, with the reason in one line.
   - **Waiting on you**: what `status` and `notices` say a person must do, such as a decision, a held stage or a stopped issue.

3. Say what you could not read: a marked gap, a command that was refused, or a time before the first change the daemon kept. Never write that nothing happened when a read failed.

```text
Merged
- #41 Ring the clock at midnight (watch#12)
Waiting on you
- watch#15 is stopped; temet-work start watch#15 lets it go on
Not read: changes before 06:10 on 14 December
```

In a scheduled run, send the report as the last line of your prompt says.
