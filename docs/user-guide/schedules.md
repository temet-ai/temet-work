# Schedules

A schedule asks the daemon for a run at a time of day, at an interval, after another schedule, or when something changes in the project, such as an issue opening or a pull request merging. A run runs a command, starts an agent session with a brief or a skill, opens an issue, or runs or pauses milestones.

## A project's schedules and your own

A project's schedules go in its `.temet/flow.toml`, beside its stages, so everyone who works on the project shares them. Your own schedules go in your machine file, `~/.config/temet-work/config.toml`, each naming the project it belongs to. When several daemons share one database, only the daemon that has claimed the project decides its runs, and a hold of the daemon stops all decisions until `temet-work resume`.

```toml
# .temet/flow.toml
[schedules]
zone = "Africa/Johannesburg"

[[schedule]]
name = "night-watch"
every = "day"
at = "22:00-02:00"
run = "scripts/check-rota"
report_on = "issue:12"

[[schedule]]
name = "report"
after = "night-watch"
run = "scripts/check-report"
```

```toml
# ~/.config/temet-work/config.toml
[[schedule]]
project = "watch"
name = "morning"
every = "weekday"
at = "06:30"
zone = "Africa/Johannesburg"
brief = "Read what merged in {repo} since yesterday and list what failed."
```

A name is unique among a project's schedules, in both files together. A schedule is on until you set `enabled = false` in its file or turn it off with `temet-work schedule PROJECT off NAME`. When the same name is in both files, the daemon names both under Problems and waits for you to rename one.

## When a run is due

Each schedule has one of these:

| Key | When it runs |
|---|---|
| `every` with `at` | `day`, `weekday`, `week` or days such as `mon,wed,fri`, at a time or within a window such as `22:00-02:00` |
| `every` alone | `hour`, or an interval from `5m` to `24h` |
| `cron` | five fields, as `30 6 * * mon-fri` for 06:30 on weekdays |
| `after` | when another schedule of the same file and project ends, whether it passed or failed |
| `on` | when the project records a change of that kind |

Times are in the schedule's `zone`, then the file's `[schedules]` zone, then UTC. After the daemon was down, a window still open or a time less than five minutes past runs at once, and older times are recorded once as missed.

## Starting on a change

With `on`, a run starts when the project records a change: `opened`, `closed`, `reopened`, `labelled`, `pull_opened`, `pull_closed`, `merged`, `push`, `check_failed`, `check_passed`, or `low_disk` when a machine's free space falls below its floor. Fields of the change filter which ones count:

```toml
# .temet/flow.toml
[[schedule]]
name = "lamps"
on = "closed"
milestone = "Night Watch 1*"
debounce = "30s"
brief = "Check issue {event.number} in {repo} on {date}."
report_on = "event"
```

A filter is a glob, a list of globs with `!` for exclusions, or a regular expression after `re:`. `debounce` waits for a quiet period, so a burst of changes makes one run. A brief and an issue's text can use the change's fields as `{event.FIELD}` and a regular expression's named groups as `{match.NAME}`. A command reads the same values from its environment, such as `$TEMET_WORK_EVENT_NUMBER` and `$TEMET_WORK_MATCH_TICKET`. `temet-work schedule PROJECT match KIND KEY PATTERN` tries a filter on the last 40 changes of that kind before you save it.

## What a run does

| The schedule has | The run |
|---|---|
| `run` | runs the command through the shell in a checkout of the project |
| `brief`, `skill` or both | starts a session with the filled brief, or with the skill as `/SKILL`; `program`, `model` and `effort` choose the runtime |
| a `[schedule.issue]` table | opens an issue in the project's tracker, with a title, body, labels and milestone |
| a `[schedule.milestone]` table | runs or pauses the milestones it names, as `temet-work milestone run` and `pause` do |

A command or session runs on the first machine in `machines` that accepts the project and has a free command or session slot, else on another known machine. `checkout` says where it works: `worktree`, a fresh worktree at the head of the default branch and the default; `folder`, your checkout as it stands; or `readers`, the shared readers' folder. A session ends by sending its result with `temet-work note --run "$TEMET_WORK_RUN" -`.

An issue table opens one issue at a time: while the last issue the schedule opened is still open, the run is skipped. A milestone table with `when_empty` waits until each milestone it names is open with no open issue left. Keep that milestone open until the next one has started, because once no open milestone matches, the run goes on waiting:

```toml
# .temet/flow.toml
[[schedule]]
name = "next-watch"
every = "hour"

[schedule.milestone]
run = "Night Watch 2*"
until = "plan-review"
when_empty = "Night Watch 1*"
```

## Queue, failures and reports

Each schedule has room for one waiting run. While a run is going, a new one waits by default; `overlap = "skip"` drops it and `overlap = "allow"` starts it alongside. `at_most = "3/h"` limits the starts over a rolling hour or day, and `retries` tries a failed run again after 30 minutes, then one hour, two and four.

Every run keeps a report: a session's result note, a command's outcome and output, or what an issue or milestone table did. `report_on = "event"` puts it in a comment on the issue or pull request of the change that started the run, and `report_on = "issue:12"` on that issue; later runs edit the same comment. A run that fails, cannot start or was missed raises a notice, which `temet-work notices` lists and the project's `notify` address receives. `keep` sets how many finished runs a schedule keeps, 50 by default.

## The schedules temet-work ships

`temet-work schedule PROJECT gallery` lists six schedules, each a session that runs a skill of the `temet-work@temet-ai` Claude Code plugin:

| Name | When | What it does |
|---|---|---|
| `morning-cleanup` | weekdays, 05:00 to 07:00 | Runs `temet-work tidy` to remove what finished issues left behind |
| `morning-report` | weekdays, 07:00 to 09:00 | Reports what merged, what failed and what waits on you |
| `docs-check` | Mondays, 06:00 to 09:00 | Opens one issue for documents that name what the code no longer has |
| `triage` | an issue opens | Gives the new issue its labels and milestone |
| `release-notes` | a `release/` branch merges | Drafts the release named after the branch |
| `disk-sweep` | a disk falls below its `disk_free_min` | Removes build output nobody changed for a week |

`temet-work schedule PROJECT copy NAME` prints one as a `[[schedule]]` table to paste into the project's flow file. `temet-work schedule PROJECT add NAME` adds it to your machine file instead. A run waits until a machine has the plugin installed for the session's runtime, and Problems says so until then. The times are in UTC until you add a `zone`.

## The schedule commands

```sh
temet-work schedule watch
temet-work schedule watch test triage --event opened number=12
temet-work schedule watch run night-watch
temet-work schedule watch report night-watch 4
temet-work schedule watch off night-watch
temet-work schedule watch on night-watch
temet-work schedule watch add bells - < bells.toml
```

| Command | What it does |
|---|---|
| `temet-work schedule PROJECT` | Lists the project's schedules and yours for it: where each comes from, whether it is on, its next time, its last run with the result, the run that waits and why |
| `test NAME [--event KIND KEY=VALUE...]` | Says what a run would do now and what would keep it waiting, and starts nothing; `--event` tries a made-up change on a schedule that starts on one |
| `match KIND KEY PATTERN` | Tries one filter on the last 40 changes of that kind |
| `run NAME` | Asks for a run now, skipping the schedule's time and debounce; it still waits under the same queue, hold and slot rules |
| `report NAME RUN` | One run's outcome, times and machine, with its log or result |
| `off NAME`, `on NAME` | Turns the schedule off or on; `off` drops a waiting run and lets a started one finish |
| `gallery`, `copy NAME`, `add NAME [-]` | The shipped schedules, as above; `add NAME -` reads your own `[[schedule]]` table from standard input |

`run`, `on`, `off` and `add` are a person's; the others only read, and agents may use them.

[Schedules](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#schedules) lists every key, and [Schedules of a project](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#schedules-of-a-project) every command.
