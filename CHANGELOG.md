# Changelog

## 0.1.0-alpha.1 (2026-12-15)

The first release. `temet-work` and `temet-workd` install through Homebrew or mise, or
build from source ([Install](docs/user-guide/install.md)).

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
- Open issues and milestones from the desktop app's list, and file an issue from the
  command line with its blockers and workflow
  ([#687](https://github.com/temet-ai/temet-work/pull/687),
  [#704](https://github.com/temet-ai/temet-work/pull/704)).
- Save an issue's stages from the desktop app, and put issues and milestones in order
  with `temet-work order`
  ([#686](https://github.com/temet-ai/temet-work/pull/686),
  [#681](https://github.com/temet-ai/temet-work/pull/681)).
- Read a short summary of each issue that changed, the pull requests merged earlier, and
  a project's documents and past agent sessions
  ([#697](https://github.com/temet-ai/temet-work/pull/697),
  [#699](https://github.com/temet-ai/temet-work/pull/699),
  [#715](https://github.com/temet-ai/temet-work/pull/715)).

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
- Set an issue's workflow to run or wait and where it stops, alone or with the issues
  that block it, and stop a milestone at a named stage
  ([#702](https://github.com/temet-ai/temet-work/pull/702),
  [#707](https://github.com/temet-ai/temet-work/pull/707),
  [#708](https://github.com/temet-ai/temet-work/pull/708)).
- Start any stage of an issue by hand, including a review, a command and the merge, move
  an issue to another stage, or discuss a closed issue in a new session
  ([#705](https://github.com/temet-ai/temet-work/pull/705),
  [#713](https://github.com/temet-ai/temet-work/pull/713),
  [#712](https://github.com/temet-ai/temet-work/pull/712),
  [#720](https://github.com/temet-ai/temet-work/pull/720),
  [#711](https://github.com/temet-ai/temet-work/pull/711),
  [#709](https://github.com/temet-ai/temet-work/pull/709)).
- A plan that finds nothing to change is reviewed, and its issue closes with the finding
  ([#722](https://github.com/temet-ai/temet-work/pull/722)).
- A plan's labels and dependencies reach the tracker, and issues that change the same
  functions are linked ([#694](https://github.com/temet-ai/temet-work/pull/694)).
- Agents on one issue ask each other numbered questions with `temet-work ask` and
  `temet-work answer` ([#696](https://github.com/temet-ai/temet-work/pull/696)).
- Read a stage's brief before its session starts, see which agents a step called, and
  resume a session from an earlier point
  ([#695](https://github.com/temet-ai/temet-work/pull/695),
  [#703](https://github.com/temet-ai/temet-work/pull/703)).
- Choose the MCP servers, plugins and skills a stage's sessions load
  ([#689](https://github.com/temet-ai/temet-work/pull/689)). A worktree starts on the issue's open
  pull request or linked branch when it has one
  ([#692](https://github.com/temet-ai/temet-work/pull/692)).
- Commands after a merge run one stage at a time for each project, and a failed one
  reopens the issues it covers ([#691](https://github.com/temet-ai/temet-work/pull/691)).
- When a result that agents have read changes, they are told, and
  `temet-work notes ISSUE --step N --as-read` shows what a step read
  ([#698](https://github.com/temet-ai/temet-work/pull/698)).
- Install the `temet-work` Claude Code plugin for the MCP tools and skills to
  triage issues, report, clean up, check docs, draft releases and free disk
  space. A schedule's `allow` list says what its session may change
  ([#729](https://github.com/temet-ai/temet-work/pull/729)).
- Enable an opt-in Claude Code shell sandbox per role
  ([#682](https://github.com/temet-ai/temet-work/pull/682)).

### Operating the daemon

- Start a PostgreSQL database with `temet-work database start`, or select your own with
  `temet-work database use`
  ([#728](https://github.com/temet-ai/temet-work/pull/728)).
- Check the runner, the GitHub token, each runtime's sign-in and the database with
  `temet-work check` ([#716](https://github.com/temet-ai/temet-work/pull/716)).
- Limit the agent sessions and commands each machine runs at once, and the worktrees of
  each project ([#700](https://github.com/temet-ai/temet-work/pull/700)).
- See what waits on a person in `temet-work notices`, and send it to a webhook
  ([#721](https://github.com/temet-ai/temet-work/pull/721)).
- Remove merged branches and finished agent terminals with `temet-work tidy`
  ([#710](https://github.com/temet-ai/temet-work/pull/710)), and find open pull requests and
  uncommitted worktrees that no issue holds under Problems
  ([#714](https://github.com/temet-ai/temet-work/pull/714)).
- Encrypt the daemon's TCP connections with a certificate that clients check by its
  fingerprint ([#685](https://github.com/temet-ai/temet-work/pull/685)).
- The daemon pauses launches on accounts that have reached their usage limit
  ([#612](https://github.com/temet-ai/temet-work/pull/612)).
- Terminal title animations no longer wake the daemon's work loop
  ([#622](https://github.com/temet-ai/temet-work/pull/622)).
- Check the daemon's connection to its store with `GET /health` on the status
  page ([#515](https://github.com/temet-ai/temet-work/pull/515)).
- Schedule project and personal runs on the daemon holding the project claim,
  triggered by time, matching repository changes or low-disk crossings
  ([#676](https://github.com/temet-ai/temet-work/pull/676),
  [#683](https://github.com/temet-ai/temet-work/pull/683)). A run starts a command or
  session, opens an issue, or runs or pauses milestones
  ([#706](https://github.com/temet-ai/temet-work/pull/706),
  [#731](https://github.com/temet-ai/temet-work/pull/731)).
- List, test, run and switch schedules with `temet-work schedule`, or add one from its
  gallery ([#723](https://github.com/temet-ai/temet-work/pull/723)). Each run reports on its issue or
  pull request ([#726](https://github.com/temet-ai/temet-work/pull/726)).
- Keep an agent's prompt out of its terminal's command line and environment
  ([#693](https://github.com/temet-ai/temet-work/pull/693)).
- Redact credentials in agent text before logging and applying events
  ([#667](https://github.com/temet-ai/temet-work/pull/667)).
