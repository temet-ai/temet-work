# How an issue runs

An issue goes through the stages of its workflow in the order its flow file gives, and the daemon starts each stage once the stages before it are done. The stages come from the project's `.temet/flow.toml`. A project without that file runs on the default flow, which ships in temet-work as [`stages/default/flow.toml`](https://github.com/temet-ai/temet-work/blob/main/stages/default/flow.toml), together with the role files of its reviewers and arbiter.

A step is one run of a stage, by one agent session or one command. `temet-work issue ISSUE` lists an issue's steps, each with its stage, machine, runtime, model and effort, and `temet-work brief print ISSUE` prints what each stage tells its session.

## The default flow

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/default-flow-dark.svg">
  <img alt="The default flow. plan by the refiner, then plan-review by plan-architect and plan-specialist, then implement by the author, then review by code-reviewer while CI runs, then merge (squash, after CI), and the issue closes. Each review has one round. A REVISE at either review goes to the arbiter. Points it upholds go back to plan or to implement, and once they are fixed the issue goes past that review without running it again. With none upheld, the issue goes on to the next stage." src="images/default-flow-light.svg" width="100%">
</picture>

| Stage | Who works on it | What ends it |
|---|---|---|
| `plan` | the refiner | The refiner records the plan as a result note and sends it with `temet-work plan` |
| `plan-review` | `plan-architect` and `plan-specialist`, at the same time | Both approve, or one blocks and the arbiter rules |
| `implement` | the author, in a worktree of its own | The author opens the pull request and runs `temet-work ready` |
| `review` | `code-reviewer` | It approves, or it blocks and the arbiter rules |
| `merge` | the daemon | The pull requests merge and the issue closes |

`temet-work status` names an issue's stage and round, such as `watch#12  implement, round 1, waiting to start  A night shift rota`. A new issue that no refiner has taken yet says `new`. A project with its own flow file shows the names in that file.

## Plan

A group that refines takes the new issues of its projects in milestone order, then in the tracker's order, with the open issues each depends on placed ahead of it, `refining_at_once` at a time. The daemon starts the refiner even while an issue this one depends on is still open. The refiner reads the issue and the code it touches at the head of the default branch, records its plan as a result note, and sends it with `temet-work plan ISSUE FILE`: one check for each "Done when" line, with what proves it. When the issue is a fix, the plan may also name a bug test, which the daemon runs at the merge base and at the head before each review round and reports to the reviewer. A refiner that finds the issue must wait for another links it first with `temet-work depend`.

The plan stage's brief tells the refiner to change no file. Once plan review passes, the "Done when" lines are the issue's acceptance criteria, and every later review judges the change against them only.

No issue waits for a deploy before it merges. Each check is something the branch and CI can show. A deploy, a wait for machines or a live figure read after a deploy goes in an "After merge" section of the plan's result note, outside the checks. A person, or the stages your flow has after the merge, carries that section out; the daemon does not read it. A change also has to work while some machines still run the old build: when it changes something both builds read or write, such as a table, a message or a file, the plan adds the new form first and leaves removing the old one to a later change.

## Plan review

Once every issue the issue depends on is done, the two reviewers start together in the project's readers folder, a shared checkout at the head of the default branch, and each reads the plan's result note. `plan-architect` checks that the plan does what the issue asks, fits the code and leaves a machine on the old build working; `plan-specialist` checks that each "Done when" line has a step and a check that can fail and that needs no deploy. Each gives its verdict with `temet-work review ISSUE approve` or `temet-work review ISSUE block POINT...`. A block is the verdict REVISE, the word the reviewers' role files use for a request to revise. When both approve, the issue goes on to `implement`.

A stage with reviewers has a number of rounds, set by `rounds`, and an arbiter. The default flow gives both reviews one round, so a REVISE in the first round is already at the limit and goes to the arbiter at once ([The arbiter](#the-arbiter)). With `rounds = 2`, the first REVISE would go straight back to the stage `on_revise` names, `plan` here, and only a REVISE in the second round would go to the arbiter.

## Implement

The author starts once:

- every issue it depends on is done;
- a work folder is free in each repository the issue changes: a git worktree of your checkout that temet-work makes for the issue, or the checkout itself when the project says `authors = "main"`; a project with `authors = 2` has at most two authors working at once;
- a machine that accepts the project has a free session ([Session and command slots](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#session-and-command-slots)).

The author works in that folder until the change merges, writes the code and opens a pull request in each repository with `Closes #N` in its description. The pull request has the issue's title, `fix(12): the gate stays open after dusk`, with the issue's number. Its brief tells it never to deploy to a shared or production machine. It then runs `temet-work ready ISSUE PULL`, without waiting for a deploy. When the stage has a `check` command, the daemon runs it at the submitted commit first, and a failure goes back to the author.

## Review

Before code review the daemon rebases the issue's branch on the default branch when it is behind, and runs the review stage's `check` when it has one. Then `code-reviewer` starts, while CI runs on the new head, and checks each of the plan's checks against the change. Red CI sends the issue back to its author in the same round, also after an approve, and the next ready starts the review again. An approve counts for the commit it was given on. When the author has pushed a new one, the same reviewer carries on its session when it can, reads only the commits since the one it approved and gives a new verdict.

The author and reviewer talk through the review ([How an issue's agents work together](working-together.md)): the author pushes fixes while the issue is in review, and the reviewer judges the new head in the same round. The reviewer then approves or blocks:

- Approves with `temet-work review ISSUE approve`. Every check is marked passed and the issue goes to `merge`.
- Blocks, the verdict REVISE, with `temet-work review ISSUE block POINT...`, naming each check that does not hold with `--failed N`. A block that names none is advice: it is recorded with its points and counts as an approve.

After a block, the author's next `ready` must reply to each point, with `--reply TEXT` once for each, saying what it did or why not.

## The arbiter

The arbiter reads the review and rules on each point with `temet-work rule ISSUE`, as `N upheld: why` or `N rejected: why`:

- With no point upheld, the issue goes on to the next stage.
- An upheld point goes back to the stage `on_revise` names: `plan` after plan review, `implement` after review. Only the upheld points go back. Once the fix is in, the ruling stands: that review does not run again, and the issue goes on to the next stage. After a code fix, the merge still waits for CI on the new head.

An author, reviewer or refiner that cannot go on without a decision it may not make puts a question to the arbiter with `temet-work arbitrate`; the answer is final and reaches the asker as a message. You can overturn a ruling afterwards ([Decisions and rules](decisions.md)).

## Merge

The daemon waits for CI, runs the merge stage's `check` when it has one, then merges each repository's pull request in turn, in the order the plan gives, with the project's `[merge] how`: `squash` unless the project file says `merge` or `rebase`. It closes the issue and the group takes the next one.

With `[checks] ci = false` the project has no CI, and the reviewer runs the plan's checks. With `[merge] by = "person"` the daemon does not merge: an approved issue waits at `merge`, and `status` shows the pull request for you to merge on the code host. Both go in `.temet-work/config.toml` and only a person changes that file.

## Starting a stage or moving an issue yourself

These commands are a person's. They work whether the issue's workflow runs by itself or waits ([Holding and stopping](holding-and-stopping.md#run-or-pause-one-issues-workflow)).

### Start a stage

```sh
temet-work start watch#12 --stage implement
```

`start ISSUE --stage STAGE` starts one stage of an issue now, whatever its workflow says: a session, the reviewers who still owe a verdict in this round, the arbiter when a ruling is due, a command, or the merge. After a workflow stopped at `plan-review`, the command above prepares the worktree and starts the author, and the stop still holds the review. The start leaves the workflow's `run` or `wait` and its stop as they were.

The stage must be due, and the daemon checks dependencies, a free session or command slot, disk space, the milestone's run, a hold and a person's stop. While an issue it depends on is open, a start of `plan` by hand is refused, although the daemon starts the refiner by itself. `temet-work issue ISSUE --json` gives each stage `can_start` and, when it cannot start, `start_refusal` with the reason. The issue's Stages card in the desktop app shows the same. On a closed issue, starting a session stage such as `plan` opens a discussion: a fresh session in the readers folder that waits for your questions and changes nothing. [Starting a named stage](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#starting-a-named-stage) has each case.

### Move an issue to another stage

```sh
temet-work move watch#12 plan
temet-work move watch#12 review
```

`move ISSUE STAGE` puts the issue at that stage of its workflow, forward or back. Take the name from the issue's `moves` list in `status --json`, which the desktop app's Move menu also uses. A move forward records the stages it passes over as skipped, and a skipped stage supplies no approval, check or pull request. A move back opens the next round of the stage. Going back to `plan` clears the plan; going back to `implement` keeps the plan and resets its checks. A move stops the agents the issue no longer needs and releases the folders it no longer uses. A move back to `implement` or earlier also drops the issue's pull requests from the record, leaving them open on the code host for you to close or reuse; the reply lists them.

A move is refused once any of the issue's pull requests has merged, and when the issue changed since you read it. The words `new` and `ready` still work and send the issue back to the planning and author queues. [Moving an issue](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#moving-an-issue) has the details.

## A flow of your own

To change the stages, copy `stages/default/flow.toml` into the project as `.temet/flow.toml` and the role files in `stages/default/agents/` into `.claude/agents/`, and edit them there. Each `[[stage]]` is one of these kinds:

| A stage with | What runs |
|---|---|
| no `reviewers`, `run` or `merge` | a session: the first one with `checkout = "worktree"` is the author's, and the first one before it is the refiner's |
| `reviewers` | each named reviewer, with the stage's `arbiter`, `rounds` and `on_revise` |
| `run` | a command, before or after the merge |
| `merge` | the merge, by the method the project's `[merge] how` sets |

A stage without `after` follows the stage before it in the file. Set `after = []` to start another stage with no predecessor, or name one or several stages to wait for. Two stages after the same one run at the same time, and a stage after both waits for both, as a merge after a security review and a code review does. `on_revise` can name any stage before the review; without it, a REVISE goes back to the nearest session before it. A review that sends work back also invalidates the results of every stage after the one it returns to. With `continues = "plan"` on the author's stage, the author carries on the session that wrote the plan, so it does not read the same code again ([Continuing the session of an earlier stage](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#continuing-the-session-of-an-earlier-stage)). [Stage dependencies](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#stage-dependencies) and [Review stages](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#review-stages) have the details, and `temet-work brief check PROJECT` lists conflicts between the stages' texts. A flow file that does not read is listed under Problems, and the project runs on the default flow until it is fixed.

One issue can have stages of its own. The refiner can propose them with its plan (`temet-work plan ISSUE --stages -`), and a person can edit them on the issue's Stages card in the desktop app.

## Messages between agents

The agents on an issue message each other with `temet-work tell`; [How an issue's agents work together](working-together.md) has the commands and how a message is delivered.

## When an agent sits idle

An agent that its issue waits on and that sits idle is reminded after 10 minutes and again after 20, and its session is stopped after 30, so a fresh one takes over. It picks up the old session when it can. The settings behind this are `remind_after`, 10 minutes, and `reminders`, 2, in the machine file's `[settings]`.

An agent that has never reported working is held as starting for three times `remind_after`, 30 minutes, and then listed under Problems; it is neither reminded nor stopped. `temet-work screen AGENT` shows what it is doing.

After three agents of one role have ended on one issue while the issue waited on them, the daemon stops starting that role and lists the issue as a problem.

An agent stopped on a usage limit is sent `continue` after 15 minutes. Each turn in a row that ends on a limit again waits longer: 30 minutes, then 60, then 2 hours.

## When an issue keeps going back

An author whose issue keeps going back steps up in effort and then to another agent ([Escalation](agents-and-runtimes.md#escalation)). When a review round blocks and the author's context holds 200,000 tokens or more (`fresh_at`), a fresh author takes the round and starts with the issue, the plan, the pull requests and the review's points.
