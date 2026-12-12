# Holding and stopping

The commands here are a person's: an agent that runs one is refused, and `temet-work` sends the person token for you at a terminal.

## Hold the daemon

```sh
temet-work hold
temet-work resume
```

`hold` stops new work until you run `resume`. While the daemon is held:

- No issue is taken for refining, no author is placed in a work folder, and no investigation starts.
- No agent starts on any issue, no fix is sent, no review round starts and nothing merges. An issue with a pull request already merged still merges the rest and closes, since stopping between repositories would leave main branches that do not match.
- Agents at work finish their turn, and their commands are still taken. An author's `ready` or a reviewer's verdict is recorded, and the stage after it waits.
- Nothing is reminded or stopped for sitting idle, so you can talk to an agent in its terminal without the daemon typing into it.
- Trackers still sync.

`temet-workd --hold` starts the daemon held. The hold is recorded, so a restart keeps it. `status` begins with a line saying the daemon is held and since when. On `resume`, the daemon takes issues and places authors at once.

## Pause one milestone

```sh
temet-work milestone pause watch "Hogswatch release"
temet-work milestone resume watch "Hogswatch release"
temet-work milestone stop watch "Hogswatch release"
temet-work milestone run watch "Hogswatch release" --until review
```

These commands change one milestone:

- `pause` starts nothing new on its issues; agents at work finish their stage and go on.
- `resume` lifts a pause. It is refused when the milestone is not paused, and it does not lift a stop.
- `stop` leaves its issues waiting for a person, and agents at work finish their stage. A stopped milestone cannot be paused; `run` it first.
- `run` lifts a pause or a stop. `--until` takes a flow stage name (`plan`, `implement`, `review` or `merge` by default). Each issue waits after that stage. The older words `refining`, `working`, `in_review` and `merging` still work.

Each takes `--at TIME`, as `hh:mm` or `yyyy-mm-dd hh:mm` in local time, to set the action for later. `temet-work milestone PROJECT MILESTONE --cancel ACTION` takes that time back. A hold of the daemon wins over any of them ([Running a milestone](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#running-a-milestone)).

## Stop one agent

```sh
temet-work stop author-3
temet-work start watch#12
```

`AGENT` is the name `status` gives. `stop` stops the agent's terminal at once. From then on, nothing waits on it, and no agent of any role starts on its issue. The issue keeps its stage, work folders, plan and review rounds, and its other agents carry on: a reviewer still running gives its verdict, and the merge still runs.

`start ISSUE` lets agents start on the issue again. The agent you stopped stays stopped, and a fresh one takes its role. `status` shows `stopped by a person` on the agent's line and on the issue's. [Stopping one agent](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#stopping-one-agent) has the details.

To take an issue back to an earlier stage, use the names in its `moves` list in `status --json`. On the default flow, use `temet-work move ISSUE plan` for a new refinement or `temet-work move ISSUE implement` for a new author working from the same plan. The words `new` and `ready` still work. Either stops every agent on the issue, releases its work folders and drops its pull requests from the record, leaving them open on the code host for you to close or reuse. It is refused once any of the issue's pull requests has merged.

## Stop the daemon

Stop `temet-workd` with Ctrl-C when it runs in a terminal. The agents keep running in their terminals, and the next `temet-workd` carries on with them: it reads its state from the database. Stopping the service alone does not keep it down under systemd: the socket unit starts the daemon again on the next request from `temet-work`, the desktop app or an agent. To stop it and keep it down, stop both units:

```sh
systemctl --user stop temet-workd.socket temet-workd.service
```

They start again at your next login if enabled; `systemctl --user disable --now temet-workd.socket temet-workd.service` keeps them off. To keep the daemon running but make it start no work, use `temet-work hold`; the hold is recorded, so it survives a restart.

## Resume an ended session

```sh
temet-work resume-agent AGENT
```

This resumes an ended agent's session on its original machine, with the same session id, runtime, model and effort. The resumed session is a new agent with its own name. It is refused for an agent that is still alive, for an unsupported runtime, for a stopped issue, and when the original machine or folder is unavailable. Only the latest agent of its role can be resumed. The issue's stage does not stop or remind the resumed session; you stop it with `temet-work stop`.
