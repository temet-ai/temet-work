# Your first issue

An issue is named by its project's id and its number in the tracker, such as `watch#12`.

## Try the sandbox in your own account

On [temet-ai/temet-work-sandbox](https://github.com/temet-ai/temet-work-sandbox), choose **Use this template** and **Create a new repository**. Select your account as the owner and name the copy `watch`. Clone your copy, replacing `YOUR-ACCOUNT` with your GitHub username.

```sh
git clone https://github.com/YOUR-ACCOUNT/watch.git
git -C watch remote get-url origin
```

Check that the URL points to `watch` under your account. From the directory that contains `watch`, add the checkout.

```sh
temet-work add "$PWD/watch"
```

If `add` opens a pull request for `.temet-work/config.toml` in your copy, review and merge it yourself. That file holds project settings. The sandbox has no `.temet/flow.toml` of its own, so it uses the stages built into temet-work from `stages/default/flow.toml`.

The example issues are files in `watch/issues/`. After you choose which issues the group takes, pick one file and use its title and body in your copy's tracker.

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

The refiner reads the issue and the code it touches, then writes a plan. The plan is a list of checks: one for each "Done when" line, each with the command, test or page that proves it. An issue the refiner can plan has four sections, the ones in temet-work's own issue template:

```markdown
## What it is for

What is wrong or missing today, and for whom.

## What changes

What needs to happen, and in which parts: crates, files, pages, commands.

## Done when

- Each line is an end state someone can see, with how it is checked and
  where: the command and what it prints, the page and state.

## Out of scope

What this work leaves out.
```

The reviewer judges the change against the "Done when" lines, so write each one so that a reviewer can check it without asking you.

If the issue must wait for another, link it in the tracker. On GitHub, use the issue's blocked-by relationship. The author does not start until the issues blocking it are done. Jira takes its "is blocked by" links and a line `Depends on #12` in the issue text; GitLab takes the line alone.

To hold an issue to checks you write yourself, apart from what the refiner plans, use `temet-work refine`:

```sh
temet-work refine watch#12 --check "the clock rings at midnight" --proven-by "cargo nextest run -p watch"
```

Each `--check` is one done-when line, and a `--proven-by` right after it says what proves it. The refiner's plan must hold them.

## After you file it

The daemon syncs the project's issues every 60 seconds unless `sync_every` says otherwise. A new issue in a milestone the group takes is refined when the group has a refining slot free, as many at once as the group's `refining_at_once`. A refiner session reads the issue and sends its plan, and the issue is ready. An author then starts in a work folder of its own once one is free and the issues blocking it are done. [How an issue runs](how-an-issue-runs.md) follows it from there.

[Watching the work](watching.md) shows how to follow it.
