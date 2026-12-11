# How an issue runs

An issue moves from stage to stage only through the daemon. `temet-work issue` and `temet-work steps` list an issue's steps: a step is one run of a stage, by one agent session or one command, with the machine, runtime, model and effort it used.

## Stages and who works in each

`temet-work status` names each issue's stage with one of these words:

| Stage | Who works on it | What ends it |
|---|---|---|
| new | nobody | A group with a free refining slot takes it, in milestone order |
| refining | the refiner | The refiner sends its plan with `temet-work plan` |
| ready | nobody | An author starts, once a work folder is free and the issues blocking it are done |
| working | the author | The author opens the pull request and runs `temet-work ready` |
| in review | the reviewer, with the author | The reviewer approves or blocks |
| fixing | the author | The author runs `temet-work ready` again |
| arbitration | the arbiter | The arbiter rules |
| merging | the daemon | The pull requests merge in turn and the issue closes |
| done | nobody | |

## Refining

The group takes new issues in milestone order, then in the tracker's order, each after the open issues it depends on, `refining_at_once` at a time. A refiner reads the issue and the code it touches at the head of the default branch, and sends a plan as YAML: one check for each "Done when" line, with what proves it. When the issue is a fix, the plan may also name a bug test, which the daemon runs at the merge base and at the head before each review round and reports to the reviewer. A refiner that finds the issue must wait for another links it first with `temet-work depend`. The refiner is stopped once its plan is in.

## Starting the author

A ready issue gets an author when two things hold: a work folder is free in each repository the issue changes, and every issue that blocks it is done. A project with `authors = 2` has at most two authors working at once. The work folder is a git worktree of your checkout that temet-work makes for the issue, or the checkout itself when the project says `authors = "main"`. The author works in it until the change merges, writes the code and opens a pull request in each repository.

## Review

When the author runs `temet-work ready ISSUE PULL`, the issue goes into review. CI runs on the change first. Red CI sends the issue back to its author in the same round and no reviewer sees that change. Once CI has passed, a reviewer starts and checks each of the plan's checks against the change.

The author and reviewer talk through the review: the author pushes fixes while the issue is in review, and the reviewer judges the new head in the same round once its checks pass. The reviewer then does one of two things:

- Approves with `temet-work review ISSUE approve`. Every check is marked passed and the issue goes to merging.
- Blocks with `temet-work review ISSUE block POINT...`. A block that names at least one check that does not hold, with `--failed N`, goes to the arbiter at once. A block that names none is advice: it is recorded with its points and counts as an approve.

After a block, the author's first `ready` must reply to each point, with `--reply TEXT` once for each, saying what it did or why not.

## Arbitration

The arbiter reads the reviewer's block and rules on each point, as `N upheld: why` or `N rejected: why`, with `temet-work rule`. With no point upheld the issue merges. An upheld point goes back to the author, and the merge follows once CI passes on the fix, with no second review. You can overturn a ruling afterwards ([Decisions and rules](decisions.md)).

An author, reviewer or refiner that cannot go on without a decision it may not make puts a question to the arbiter with `temet-work arbitrate`. The arbiter's answer is final and reaches the asker as a message.

## Merging

The daemon waits for CI, then merges each repository's pull request in turn, in the order the plan gives, with the project's `[merge] how`: `squash` unless the project file says `merge` or `rebase`. It closes the issue and the group takes the next one.

Two project settings change this. With `[checks] ci = false` the project has no CI, and the reviewer runs the plan's checks. With `[merge] by = "person"` the daemon does not merge: an approved issue waits in merging, and `status` shows the pull request for you to merge on the code host. Both go in `.temet-work/config.toml` and only a person changes that file.

## Messages between agents

The agents on an issue can message each other: `temet-work tell ISSUE ROLE -` sends the text on standard input to the refiner, author, reviewer or arbiter of the issue. The recipient hears it when its turn ends. A message moves no stage.

## When an agent sits idle

An agent that its issue waits on and that sits idle is reminded after 10 minutes and again after 20, and its session is stopped after 30, so a fresh one takes over. It picks up the old session when it can. The settings behind this are `remind_after`, 10 minutes, and `reminders`, 2, in the machine file's `[settings]`.

An agent that has never reported working is held as starting for three times `remind_after`, 30 minutes, and then listed under Problems; it is neither reminded nor stopped. `temet-work screen AGENT` shows what it is doing.

After three agents of one role have ended on one issue while the issue waited on them, the daemon stops starting that role and lists the issue as a problem.

An agent stopped on a usage limit is sent `continue` after 15 minutes. Each turn in a row that ends on a limit again waits longer: 30 minutes, then 60, then 2 hours.

## When an issue keeps going back

An author whose issue keeps going back steps up in effort and then to another agent ([Escalation](agents-and-runtimes.md#escalation)). When a review round blocks and the author's context holds 200,000 tokens or more (`fresh_at`), a fresh author takes the round and starts with the issue, the plan, the pull requests and the review's points.
