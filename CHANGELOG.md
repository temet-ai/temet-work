# Changelog

## 0.1.0-alpha.1 (unreleased)

### Managing projects

- Use the CLI to change projects, groups and agents. The daemon saves the changes
  to the machine file ([#532](https://github.com/temet-ai/temet-work/pull/532)).
- Check which stage and review round an issue has reached in `temet-work status`
  or the JSON view ([#648](https://github.com/temet-ai/temet-work/pull/648)).
  The issue history brings together agent activity, client actions and merges
  ([#630](https://github.com/temet-ai/temet-work/pull/630)).
- In the desktop app, filter a milestone and see who is working on each issue.
  The app redraws only the parts that change
  ([#525](https://github.com/temet-ai/temet-work/pull/525),
  [#524](https://github.com/temet-ai/temet-work/pull/524)).
- Edit issues, milestones and repository labels, and upload images up to 10 MiB
  through the daemon ([#650](https://github.com/temet-ai/temet-work/pull/650)).
- Draw project boards and issue views from each issue's workflow stages, showing
  waits, direct blockers and transitive dependencies
  ([#652](https://github.com/temet-ai/temet-work/pull/652),
  [#656](https://github.com/temet-ai/temet-work/pull/656)).
- Show board freshness, tracker reads, account health and machine capacity in
  the status bar ([#678](https://github.com/temet-ai/temet-work/pull/678)), and
  inspect effective settings, defaults and sources as JSON
  ([#669](https://github.com/temet-ai/temet-work/pull/669)).

### Running a workflow

- Choose the model and effort for each stage. Authors work in separate Git
  worktrees with project-specific setup
  ([#552](https://github.com/temet-ai/temet-work/pull/552),
  [#528](https://github.com/temet-ai/temet-work/pull/528)).
- Issues opened by outside contributors on GitHub wait for a person to send
  them to a refiner ([#649](https://github.com/temet-ai/temet-work/pull/649)).
- Check the reviewed change against the latest default branch before merging.
  Project commands can run after the merge while the next issue gets underway
  ([#647](https://github.com/temet-ai/temet-work/pull/647),
  [#547](https://github.com/temet-ai/temet-work/pull/547)).
- Define custom per-issue and project workflows with plan review before
  implementation, parallel independent review stages joined before merge, and
  flow commands run before review or merge
  ([#651](https://github.com/temet-ai/temet-work/pull/651),
  [#654](https://github.com/temet-ai/temet-work/pull/654),
  [#663](https://github.com/temet-ai/temet-work/pull/663),
  [#674](https://github.com/temet-ai/temet-work/pull/674),
  [#680](https://github.com/temet-ai/temet-work/pull/680)).
- Check each submitted worktree and rebase issue branches before review
  ([#658](https://github.com/temet-ai/temet-work/pull/658)), give authors time
  to push before an automatic stop
  ([#665](https://github.com/temet-ai/temet-work/pull/665)), and ask reviewers
  for a verdict once per round when they exceed their request budget
  ([#666](https://github.com/temet-ai/temet-work/pull/666)).
- Install the `temet-work` Claude Code plugin for the MCP tools and skills to
  triage issues, report, clean up, check docs, draft releases and free disk
  space. A schedule's `allow` list says what its session may change
  ([#606](https://github.com/temet-ai/temet-work/issues/606)).
- Enable an opt-in Claude Code shell sandbox per role
  ([#682](https://github.com/temet-ai/temet-work/pull/682)).

### Operating the daemon

- The daemon pauses launches on accounts that have reached their usage limit
  ([#612](https://github.com/temet-ai/temet-work/pull/612)).
- Terminal title animations no longer wake the daemon's work loop
  ([#622](https://github.com/temet-ai/temet-work/pull/622)).
- Check the daemon's connection to its store with `GET /health` on the status
  page ([#515](https://github.com/temet-ai/temet-work/pull/515)).
- Schedule project and personal runs on the daemon holding the project claim,
  triggered by time, matching repository changes or low-disk crossings
  ([#676](https://github.com/temet-ai/temet-work/pull/676),
  [#683](https://github.com/temet-ai/temet-work/pull/683)).
- Redact credentials in agent text before logging and applying events
  ([#667](https://github.com/temet-ai/temet-work/pull/667)).
