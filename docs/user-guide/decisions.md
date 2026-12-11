# Decisions and rules

Rulings and choices that agents record are decisions, and `temet-work status` lists them. You read them afterwards, overturn the ones you disagree with, and decide which of the rules they propose to keep.

## What becomes a decision

- An arbiter's ruling, recorded with its two options, merge or fix first.
- A choice an agent records itself with `temet-work choose`. Any agent working on the issue may, whatever its role. It names the question, at least two options it weighed, the one it took, why, and what overturning it costs:

```sh
temet-work choose watch#12 --question "Which clock source?" \
  --option "system time" --option "an injected clock" \
  --took "an injected clock" --why "the tests set the time" --cost low
```

  `--cost` is `low`, `medium` or `high`. The choice moves no stage and stops no agent; work carries on at once.
- A ruling on a question an agent put to the arbiter with `temet-work arbitrate`.

`status` lists each decision with a number, its numbered options, the option taken, who decided and why, and its cost to undo.

## Overturn a decision

```sh
temet-work overturn DECISION OPTION REASON
```

`DECISION` and `OPTION` are the numbers `status` lists. Options count from 1, and `REASON` is required. What the overturn changes depends on how far the issue has got:

- A ruling that upheld no point, before the merge: the issue goes back to its author with your reason as the thing to fix.
- A ruling that upheld a point and sent the change back, while the author is fixing it or the issue is in review: the author's fix finishes, no review is asked for again, and the issue merges once the checks pass. A reviewer still running is stopped.
- After the merge: nothing changes. The overturn is recorded.
- A choice that is not a ruling changes no stage.

The daemon records who overturned the decision and why, and `status` shows it as overturned with your reason.

## Rules from overturns

Every overturn also proposes a rule: the decision's question, the option you now prefer and your reason. `status` lists proposed and kept rules under Rules. A brief is the instructions the daemon writes for each agent it starts, and the refiner, author, reviewer and arbiter all read one. You answer a proposal with `temet-work proposal`:

```sh
temet-work proposal RULE keep
temet-work proposal RULE drop
temet-work proposal RULE trial
```

- `keep` adds the rule to every brief written from then on, for every role, under "Rules from overturned decisions". Agents already running keep the brief they started with.
- `drop` removes the rule from `status` and from every brief.
- `trial` puts the rule on trial in the group that started the rule's issue. It takes the next `trial_issues` issues that group starts, 5 unless a setting says otherwise, and compares overturned decisions and review rounds per issue with the same number of issues the group merged before. The rule is kept when neither count rose and reverted otherwise. A trial needs a group that has merged at least that many issues, and only one rule of a group is on trial at a time. [Rules on trial](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#rules-on-trial) has the details.

## Who may run which command

The daemon starts every agent with an id and a secret of its own, and checks both on every command. A command that names no agent is a person's. Any person's command that changes something needs the person token, `~/.config/temet-work/person-token`, which `temet-work` sends when you run it at a terminal; commands that only read need none. [How the daemon knows who sent a command](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#how-the-daemon-knows-who-sent-a-command) has the details.

| Sender | May run |
|---|---|
| The refiner of an issue | `plan`, `depend`, and `set` and `unset` for the issue it refines, for settings an agent may set; `runtime`, `permission`, `ci`, `compact_at`, `fresh_at` and the others only a person sets are refused. Its `model` and `effort` are recorded for the issue's author |
| The author of an issue | `ready`, `depend` |
| The reviewer of an issue | `review` |
| The arbiter of an issue | `rule` |
| Any agent working on the issue | `choose`, `tell`, and `arbitrate` for the refiner, author and reviewer |
| A person | `rule`, `set` and `unset` for any setting at any level ([the settings chain](https://github.com/temet-ai/temet-work/blob/main/docs/settings.md#the-chain)), and the commands only a person runs: `overturn`, `proposal`, `hold`, `resume`, `move`, `refine`, `stop`, `start`, `assign`, `unassign`, `resume-agent`, `milestone` and `experiment start` |

A person who runs `plan`, `ready` or `review` is refused with the owning role named, because those would skip the work an agent is there to do. To get a stuck agent moving, a person rules or changes settings with `set` and `unset`. An agent that runs a person's command is refused, even with its own secret. The commands that only read, such as `status`, `issue` and `screen`, are open to anyone.

An agent may run `plan`, `ready`, `review` or `rule` only on the issue it works on. A refusal names the command and its owner, for example: `plan for watch#12 is the refiner's: refiner-3 is working on it; you are author-2`.
