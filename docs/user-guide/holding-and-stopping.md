# Holding and stopping

The commands here are a person's: an agent that runs one is refused, and `temet-work` sends the person token for you at a terminal.

## Hold the daemon

```sh
temet-work hold
temet-work resume
```

`hold` stops new work until you run `resume`. While the daemon is held:

- No issue is taken for planning, no author is placed in a work folder, and no investigation starts.
- No agent starts on any issue, no fix is sent, no review round starts and nothing merges. An issue with a pull request already merged still merges the rest and closes, since stopping between repositories would leave main branches that do not match.
- Agents at work finish their turn, and their commands are still taken. An author's `ready` or a reviewer's verdict is recorded, and the stage after it waits.
- Nothing is reminded or stopped for sitting idle, so you can talk to an agent in its terminal without the daemon typing into it.
- Trackers still sync, and schedules decide no runs.

`temet-workd --hold` starts the daemon held. The hold is recorded, so a restart keeps it. `status` begins with a line saying the daemon is held and since when. On `resume`, the daemon takes issues and places authors at once.

## Pause one project

```sh
temet-work pause rota
```

Nothing starts on `rota` by itself until you run `temet-work start rota`, and your other projects go on. Agents at work finish their stage. You can still run one stage of one issue:

```sh
temet-work start rota#12 --stage plan
```

That stage runs, and the next one waits for you. The pause is kept through a restart and holds on every machine that shares the database.

## Stop the daemon

Stop `temet-workd` with Ctrl-C when it runs in a terminal. The agents keep running in their terminals, and the next `temet-workd` carries on with them: it reads its state from the database. Stopping the service alone does not keep it down under systemd: the socket unit starts the daemon again on the next request from `temet-work`, the desktop app or an agent. To stop it and keep it down, stop both units:

```sh
systemctl --user stop temet-workd.socket temet-workd.service
```

They start again at your next login if enabled; `systemctl --user disable --now temet-workd.socket temet-workd.service` keeps them off. To keep the daemon running but make it start no work, use `temet-work hold`.

## Pause or run one milestone

```sh
temet-work milestone pause watch "Hogswatch release"
temet-work milestone resume watch "Hogswatch release"
temet-work milestone stop watch "Hogswatch release"
temet-work milestone run watch "Hogswatch release" --until plan-review
```

These commands change one milestone:

- `pause` starts nothing new on its issues; agents at work finish their stage and go on.
- `resume` lifts a pause. It is refused when the milestone is not paused, and it does not lift a stop.
- `stop` leaves its issues waiting for a person, and agents at work finish their stage. A stopped milestone cannot be paused; `run` it first.
- `run` lifts a pause or a stop. `--until` takes a stage name from the project's flow or from the flow of an issue in the milestone. Each issue runs that stage and the stages it needs, including their revisions, then waits, and `status` says `Hogswatch release runs only to plan-review`. An issue whose flow has no stage of that name runs to its end. `run` again without `--until` clears the limit. The older words `refining`, `working`, `in_review` and `merging` still work.

Each takes `--at TIME`, as `hh:mm` or `yyyy-mm-dd hh:mm` in local time, to set the action for later. `temet-work milestone PROJECT MILESTONE --cancel ACTION` takes that time back. An issue's own workflow stop still applies inside a running milestone, and a hold of the daemon wins over all of them ([Running a milestone](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#running-a-milestone)). A schedule can run or pause milestones for you ([Schedules](schedules.md)).

## Run or pause one issue's workflow

Every issue's workflow runs by itself unless a person sets it to wait. To keep an issue from starting its next stage, or to let it run only up to a stage:

```sh
temet-work workflow watch#12 wait
temet-work workflow watch#12 run
temet-work workflow watch#12 run --until plan-review
temet-work workflow watch#12 run --until end
```

`wait` starts no new stage of the issue; a session at work finishes its stage. The issue's Stages card in the desktop app then says `paused`, as does its `waits` list in `status --json`. `run` lets the stages start again. `--until STAGE` saves a stop: the issue runs that stage and the stages it needs, then waits, and the same places say `stopped at plan-review`. A later `run` or `wait` without `--until` keeps the saved stop, and `--until end` clears it.

To set the same control on the issues that block it, add `--chain`: the command then changes the issue and its open blockers, nearest first. `--dry-run` lists the issues and what each would get, and changes nothing:

```sh
temet-work workflow watch#12 run --until plan-review --chain --dry-run
```

Each line of the answer names one issue, such as `watch#12 run until plan-review`. To start one stage of a waiting issue, or move it to another stage, see [Starting a stage or moving an issue yourself](how-an-issue-runs.md#starting-a-stage-or-moving-an-issue-yourself). [Previewing and changing run controls](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#previewing-and-changing-run-controls) has the refusals and the versions the command checks.

## Stop one agent

```sh
temet-work stop author-3
temet-work start watch#12
```

`AGENT` is the name `status` gives. `stop` stops the agent's terminal at once. From then on, nothing waits on it, and no agent of any role starts on its issue. The issue keeps its stage, work folders, plan and review rounds, and its other agents carry on: a reviewer still running gives its verdict, and the merge still runs.

`start ISSUE`, without `--stage`, lets agents start on the issue again. The agent you stopped stays stopped, and a fresh one takes its role. `status` shows `stopped by a person` on the agent's line and on the issue's. [Stopping one agent](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#stopping-one-agent) has the details.

## Resume an ended session

```sh
temet-work resume-agent AGENT
```

This resumes an ended agent's session on its original machine, with the same session id, runtime, model and effort. The resumed session is a new agent with its own name. It is refused for an agent that is still alive, for an unsupported runtime, for a stopped issue, and when the original machine or folder is unavailable. Only the latest agent of its role can be resumed. The issue's stage does not stop or remind the resumed session; you stop it with `temet-work stop`.
