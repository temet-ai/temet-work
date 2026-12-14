---
name: temet-schedules
description: Lists, adds, tests, runs and turns on or off a project's temet-work schedules, from the gallery temet-work ships or a person's own. Use for any request to run something at a time, or when something happens, in a temet-work project.
---

# Schedules

A schedule says when something runs, at a time or on a change in the repository, and what it starts: a command, or a session with a skill or instructions. The daemon runs it on one machine that accepts the project.

Every command takes the project's id, such as `watch`. Ask for it when the request does not name it. `temet-work status` lists the ids.

## Steps

1. See what the project has. Each schedule is listed with its next run, its last result and whether it is on:

   ```sh
   temet-work schedule watch
   ```

2. Look for a ready one, and test it before you add it:

   ```sh
   temet-work schedule watch gallery
   temet-work schedule watch copy triage
   ```

   `copy` prints the schedule's table and changes nothing.

3. Ask who the schedule is for.

   - For the person alone, `add` puts it in their own machine file, and it applies at once:

     ```sh
     temet-work schedule watch add triage
     ```

   - For everyone on the project, put the table `copy` printed in `.temet/flow.toml` and change it there as any other change to the project is made, with a commit and a review. It applies once it is on the default branch.

   A name is used once in a project. When it is taken, change the schedule that has it.

4. For one that the gallery does not have, write its `[[schedule]]` table. [The configuration guide](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#when-a-run-is-due) lists every key. Add it for the person by giving the table on standard input:

   ```sh
   temet-work schedule watch add lamps - <<'TOML'
   [[schedule]]
   name = "lamps"
   every = "weekday"
   at = "06:30"
   zone = "Africa/Johannesburg"
   run = "scripts/check-lamps"
   TOML
   ```

5. Test it, and tell the person when it next runs and what it would do. A test starts nothing:

   ```sh
   temet-work schedule watch test lamps
   temet-work schedule watch test triage --event opened number=12
   ```

   For a filter, `match` shows which recent changes a pattern accepts:

   ```sh
   temet-work schedule watch match merged branch 'release/**'
   ```

## Running one, and turning it off

```sh
temet-work schedule watch run lamps
temet-work schedule watch report lamps 4
temet-work schedule watch off lamps
temet-work schedule watch on lamps
```

`run` asks for a run now, and it waits its turn like any other. `report` prints what run 4 said. `off` stops later runs and lets one that has started finish.

## What a scheduled session may change

A scheduled session reads the project and sends its own result. It changes something only when its schedule's `allow` list names that change:

| `allow` | The session may |
| --- | --- |
| `labels` | add labels to the issue whose opening started it |
| `milestone` | put that issue in a milestone |
| `file` | file an issue in the project |
| `tidy` | clean up the project's finished work |

A schedule whose skill comes from this plugin needs the plugin installed on the machine that runs it, in the account the session uses.

Adding, running and turning a schedule on or off are a person's commands. If one is refused for a person token, give the person the command to run themselves.
