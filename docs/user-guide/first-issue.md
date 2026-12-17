# Your first issue

An issue is named by its project's id and its number in the tracker, such as `watch#12`.

## Choose the repository and the issues

A group takes every open issue of its projects, in milestone order, unless its `milestones` list says otherwise. Start with a repository whose open issues you want worked, or list the milestones the group should take, first to last:

```toml
# ~/.config/temet-work/config.toml
[[group]]
id = "group-1"
projects = ["watch"]
milestones = ["Hogswatch release", "Later"]
```

The same change from the command line:

```sh
temet-work group set group-1 milestones="Hogswatch release,Later"
```

The daemon checks the change as it checks a saved file, applies it and writes the file again. An issue with no milestone is taken only by a group that lists none. When no group does the work an issue needs next, `temet-work status` says so on the issue, as `no group refines watch's issues with no milestone`.

A group works the milestones it lists from the start; you do not have to run them. `temet-work milestone` commands pause or stop one milestone later ([Holding and stopping](holding-and-stopping.md)).

## Write the issue

The refiner reads the issue and the code it touches, then writes a plan. The plan is a list of checks: one for each "Done when" line, each with the command, test or page that proves it.

Write the title as `type: description`, such as `fix: the gate stays open after dusk`. The type is one of `fix`, `feat`, `perf`, `refactor`, `docs`, `test` and `chore`, and the description says in at most 80 characters what is wrong or missing. Leave the number out. temet-work puts it in once the issue has one: `fix(12): the gate stays open after dusk`. A project with its own `.temet/flow.toml` sets its types there, or takes any title ([Issue format](../configuration.md#issue-format)).

An issue the refiner can plan has four sections, the ones in temet-work's own issue template:

```markdown
## What it is for

One sentence: what happens now, and what is expected instead.

## What changes

What needs to happen, and in which parts: crates, files, pages, commands.

## Done when

- Each line is an end state someone can see, with how it is checked and
  where: the command and what it prints, the page and state.

## Out of scope

What this work leaves out.
```

The reviewer judges the change against the "Done when" lines, so write each one so that a reviewer can check it without asking you. The branch and its checks must be able to show it before the merge. The refiner puts a deploy, a wait for machines or a live figure read after a deploy in the plan's "After merge" section, so that the pull request does not wait for it ([Plan](how-an-issue-runs.md#plan)).

If the issue must wait for another, link it in the tracker. On GitHub, use the issue's blocked-by relationship. The author does not start until the issues blocking it are done. Jira takes its "is blocked by" links and a line `Depends on #12` in the issue text; GitLab takes the line alone.

To hold an issue to checks you write yourself, apart from what the refiner plans, use `temet-work refine`:

```sh
temet-work refine watch#12 --check "the clock rings at midnight" --proven-by "cargo nextest run -p watch"
```

Each `--check` is one done-when line, and a `--proven-by` right after it says what proves it. The refiner's plan must hold them.

## After you file it

The daemon syncs the project's issues every 60 seconds unless `sync_every` says otherwise. A new issue in a milestone the group takes goes to the `plan` stage when the group has a refining slot free, as many at once as the group's `refining_at_once`. The refiner writes the plan, two reviewers check it in `plan-review`, and an author then starts in a work folder of its own once one is free and the issues blocking it are done. [How an issue runs](how-an-issue-runs.md) follows it from there.

To read the reviewed plan before any code is written, run `temet-work workflow ISSUE run --until plan-review` once the daemon has synced the issue. `temet-work workflow ISSUE wait` stops it before its next stage ([Holding and stopping](holding-and-stopping.md)). To keep new issues from being taken at all, leave them out of the milestones the group takes, or pause their milestone.

[Watching the work](watching.md) shows how to follow it.
