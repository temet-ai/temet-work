---
name: docs-check
description: Finds the places where a project's documents name a file, command, flag or setting its code no longer has, and files one issue that lists them. Use for a scheduled docs check or when a person asks whether a temet-work project's docs still match its code.
---

# Docs check

Find statements in the project's documents that name something the code no longer has, and file at most one issue for all of them. Change no document.

The project is `$TEMET_WORK_PROJECT` in a scheduled run. Otherwise ask for its id when the request does not name it. Work in a checkout of the project.

## Steps

1. Choose the commit to check, and use it in every command that follows. It is the head of the default branch, which is what a scheduled run has checked out:

   ```sh
   git rev-parse HEAD          # in a scheduled run
   git rev-parse origin/HEAD   # otherwise, after git fetch
   ```

2. In a scheduled run, stop early when no code changed. `$TEMET_WORK_SINCE` is the commit of the last run:

   ```sh
   git diff --name-only "$TEMET_WORK_SINCE" COMMIT
   ```

   If every path listed is a document, report that no code changed and stop. If `$TEMET_WORK_SINCE` is empty or Git does not know it, check everything.

3. List what the documents name. They are `README.md`, `AGENTS.md`, `CLAUDE.md` and the Markdown files under `docs/`. Look for file paths, commands, flags, setting keys, environment variables and function names. Leave out examples that are plainly made up, text about other programs, and records of past work such as a changelog. When code changed since the last run, start with the names in what changed.

4. Check each name against the code at that commit:

   ```sh
   temet-work search watch 'night-watch' --at COMMIT
   temet-work show watch src/lamps.rs --at COMMIT
   ```

   A name is stale when the code does not have it and the document says it does. Read the lines around it before you decide.

5. If nothing is stale, report that every document matches COMMIT and file nothing.

6. If something is stale, file one issue with this exact title, so the daemon refuses a second one while the first is open:

   ```sh
   temet-work file watch "docs: the docs name what the code no longer has" - <<'BODY'
   ## What it is for
   The docs name things the code no longer has at COMMIT, and should name only what it has.

   ## What changes
   - docs/lamps.md:14 names `--wick`. The flag is now `--oil` (src/lamps.rs:30).
   - README.md:52 names scripts/trim, which was removed. Nothing replaces it.

   ## Done when
   Each line above names what the code has, or is gone.

   ## Out of scope
   Changes to the code.
   BODY
   ```

   Give each stale name its path and line, and what the code has now. In a scheduled run, put the marker line your prompt gives, the value of `$TEMET_WORK_RUN_MARKER`, on a line of its own at the end of the text.

7. Report the issue's id and how many lines it lists.

## When the filing is refused

- If an open issue has that title already, read it with `temet-work issue` and report its id and which of your findings it does not list. File nothing else.
- If the project's issue format needs another heading or line, add it and send the issue once more. A missing `Filed by session ID.` line takes `$TEMET_WORK_RUN` as its ID in a scheduled run.
- If the refusal names a person token or the schedule's `allow` list, this session may not file. Report the findings and the refusal's own words.

In a scheduled run, send the report as the last line of your prompt says.
