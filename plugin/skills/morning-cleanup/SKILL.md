---
name: morning-cleanup
description: Cleans up what a project's finished issues left behind (worktrees, branches and closed terminals) on every machine with temet-work tidy, and reports what went and what stayed. Use for a scheduled cleanup or when a person asks to clean up finished work in a temet-work project.
---

# Morning cleanup

`temet-work tidy` decides what may go. Run it and report its answer. Remove nothing by hand, even when its answer says something was kept.

The project is `$TEMET_WORK_PROJECT` in a scheduled run. Otherwise ask for its id when the request does not name it. `temet-work status` lists the ids.

## Steps

1. See what would go. This changes nothing:

   ```sh
   temet-work tidy watch --dry-run
   ```

2. If a line says `would remove`, clean up, once:

   ```sh
   temet-work tidy watch
   ```

   Both print one line for each item, with its machine first, what it is, and what happened to it: `removed`, `already absent`, `kept (why)` or `failed (why)`. A machine that could not be reached has a `failed` line that says its checkout is unreachable.

3. Report, by machine, what was removed, what was kept with its reason, what failed, and which machines could not be reached:

   ```text
   tower: removed the worktree and branch of watch#12
   tower: kept the worktree of watch#15 (changes not committed)
   yard: could not be reached
   ```

   When nothing went, say so and still list the machines that could not be reached.

In a scheduled run, send the report as the last line of your prompt says. If `tidy` is refused, report its reason in full and stop.
