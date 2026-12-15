---
name: disk-sweep
description: Frees disk space on this machine by removing build output in a project's checkout and worktrees that Git ignores and nothing has changed for seven days. Use when a disk runs low or when a person asks to clear old build output of a temet-work project.
---

# Disk sweep

Remove old build output from the project in the current folder. It touches this machine only.

## What may go

`sweep.py` removes a folder only when all of these hold:

- it is named `target`, `.next` or `__pycache__`, or it is `.cache` inside `node_modules`;
- it is in this project's checkout or in one of its worktrees that Git lists;
- Git ignores it and tracks no file in it;
- nothing in it, at any depth, changed in the last seven days;
- it is a real folder, reached through no link.

It checks each folder again just before it removes it.

## Steps

1. See what would go. This changes nothing:

   ```sh
   python3 "${CLAUDE_SKILL_DIR}/sweep.py"
   ```

2. If it lists a folder as `would remove`, remove them:

   ```sh
   python3 "${CLAUDE_SKILL_DIR}/sweep.py" --apply
   ```

3. Report each folder removed with its size, each one that failed with its reason, and the free space before and after, as the script prints them:

   ```text
   removed /home/vimes/src/watch/target, 6.1 GB
   free space: 11.0 GB before, 17.1 GB after
   ```

Remove nothing the script keeps, whatever its size. In a scheduled run, send the report as the last line of your prompt says.
