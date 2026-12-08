---
session_id:
  - 7bb2fb4e-ea63-41fd-bb34-aad02f0a2882
  - c14f6d16-7688-4e50-99d4-32021f0e29db
  - a8be342d-b7b2-4e65-bf6b-bcd753f14a12
  - e8a3f968-4a28-4974-9d3e-a7c97cb4efd3
---

# What temet-work holds

Every screen, command and message in temet-work is about one of these objects. The app,
the CLI and the MCP server show and change them through the same commands. The core crate
defines areas, projects, groups, agents, work folders, issues, plans, checks, review
rounds, decisions, experiments, analyses, offerings, steps and events today. A milestone is an id on its issues, with
the due date its tracker gives. The other objects are not built yet.

## Objects

| Object | Belongs to | What it is |
|---|---|---|
| Area | the app | Projects that work together, and the tracker of its own issues when one tracker project serves them all (`docs/areas.md`). |
| Project | the app or an area | A repository: the tracker its issues come from (GitHub, GitLab or Jira), the code host its pull requests are on, and its work folders. |
| Setting | a level: global, area, project, milestone, experiment or task | A value that says how work is done, such as the runtime, model or review rounds, for every role or one role. The most specific level that sets it wins (`docs/settings.md`). |
| Group | the app | Sessions working together on a goal: its agents and the issues it has taken, from one or more projects, in the order of the milestones it works on. The daemon coordinates a group; no agent does. Groups run side by side and do not wait on each other. |
| Agent | a group | One session: its role (refiner, author, reviewer, arbiter, investigator, analyst), machine, work folder, terminal and state. The settings give its runtime and model by its issue and role (`docs/settings.md`). When it ends, its last reading of tokens and cost is kept on it as `used`, with what it added over the session it carried on (`docs/privacy.md`). Its start keeps the key of its launch text; where each passage of that text lies in it is kept as a text beside it, under that key followed by `/spans` (a JSON list of each passage's name and its start and end in bytes), which a `TextKept` event marks on every daemon. A replay of a change to a role's brief passages takes its control from the newest agent of the role whose launch text has those spans kept (`World::agent_control`). |
| Machine | the app | Where agents run, with its build slots: the most issues whose author or reviewer builds there at once, from the machine file's `[[machine]]` `slots`. The core holds each machine's slots and the machine each issue holds one on (`World::slots`, `World::slot_holders`). |
| Limit | the app | An account's usage: the usage windows its runtime last reported, each with its percent used and reset time, and the time until which no agent starts on it, from a limit error or a window at 100%. An account is a runtime on a machine. The core keeps the windows (`World::usage`) and the hold (`World::limits`), both in the database, and `status` shows them on one line per account (`docs/commands.md`, "An account at its usage limit"). |
| Rule | the app or a project | A line in an agent's brief or in the config, with where it came from (a ruling, an overturned decision, a measured change), its state (proposed, on trial, kept, reverted or dropped) and, once a person puts it on trial, what it is measured by: decisions overturned and review rounds per issue, over the next issues its group starts against as many the group merged before (`docs/commands.md`, "Rules on trial"). The rule's own issue may be among those it is measured against, and when its overturn came before its merge it raises their count. |
| Experiment | a project | A change tried on a share, 1 to 99 percent, of the project's new issues: a role's brief, a corpus variant, a role's runtime, model or effort, or a workflow's stages. It holds who started it (a person, or a gate record), the score it is judged by and which way is better, how many done issues each arm needs, its budget, its members with the arm each joined, the cents its members have cost so far, and once it ends the result and the decision that records it. It is kept or reverted by one of the per-issue scores `temet-work scores` gives (`docs/commands.md`, "Experiments"). A rule on trial is listed as one, `rule-N`. |
| Step | an issue | One run of a stage of the issue's workflow, one session or one command, started by a client (`start_step`, `docs/commands.md`): its stage and seat, machine, times, how it ended, the client's body, and what it started with: the key of its stage brief, the issue's text key, its runtime, model, effort, agent and base commit, and its corpus manifest (`World::steps`). A replay takes its control from a stage's newest steps, unless its change has brief pieces (Agent, above). |
| Analysis | a group | One run of the group's analyst on one score group (a stage run by one brief and one agent, keyed `STAGE\|BRIEF\|AGENT`): what started it (the weekly turn, or that score group's fall below its interval), its analyst agents, when it started and ended, how it ended (done, done with an offering, its session ended, or stopped at its budget with the cents it cost) and its offering. The core keeps each group's last analysis (`World::analyses`), the score groups that fell and have not recovered (`World::falls`), and the latest daily trend read, each score group's count, means and interval (`World::trends`) (`docs/commands.md`, "The analyst and its offerings"). |
| Piece | a project, a machine's config folder, the kept rules or a project's stages | One piece of instruction text the starts showed: its scope and path, the latest 64 texts it held by hash with their size and tokens and when each was first seen, the text in force and when it was set, the starts that loaded it on each of the last 7 days by project, the runtimes that showed it, and the direct changes seen whose gates have not opened (`World::pieces`) (`docs/commands.md`, "The gate on changes to the instructions"). |
| Gate | a project | One change to the instructions and every check on it: the pieces it changes with the hash and key of each text before and after, who proposed it (an agent, the analyst, a person's overturn tried as a rule, or a person's direct change), its cost in tokens a day and prompt-cache shares, its conflict check with the reviewer's conflicts and a person's resolutions, its replay and live experiment with each score's 95% interval, where it stands and why, its revert decision, the issue of the start that put a proposal's text in place before it was judged, and the writes that put a text in place, each with whether it undoes the one before, whether the code host carried it out, and its pull request (`World::gates`). |
| Offering | a project | One change an analyst offered: instruction pieces, a role's runtime, model or effort, a code change filed as an issue, or a lesson for mike. It holds the pattern it answers, the working-set cases it expects to fix and to break, its replays and their reports (the working set's with each named case's mean score in both arms, the holdout's with none), each step through a gate (offer, checks, working, holdout, live, outcome) with why and a person's overturn, where it stands, and its experiment, filed issue or mike lesson. It is not a rule: an overturn of it proposes none (`World::offerings`). |
| Milestone | a project or area | From the tracker. A group's focus is a list of milestones. |
| Issue | a project, in a milestone or none | From the tracker. One group at a time takes it through the loop. |
| Work folder | a project | A checkout on one machine, held by one issue at a time (an issue holds one in each repository it changes), with a target directory that stays warm between issues. |
| Plan | an issue | Written by the refiner as YAML: the checks and, for an area's issue, the repositories it changes in merge order (`repos`). The parts and who does each are not built yet. |
| Check | a plan | One "Done when" line from the issue, the test or command that proves it, and its state: waiting until a change is checked, running while CI and then the reviewer check one, then passed or failed as the reviewer finds it. A change sent back before the reviewer judged it, or whose review a person's overturn waived, puts a running check back to waiting. CI's pass or fail is the issue's, not a check's. |
| Pull request | an issue | The branch, CI, and the review rounds. An issue has one in each repository it changes. |
| Review round | a pull request | The reviewer's verdict and blocking points. Each point has the author's reply, sent with the first ready after the block, and a state: open until the next round judges it, then open or resolved. A point kept open joins the next block. A dispute between them goes to an arbiter. Once the issue settles it, the round keeps its outcome (an approval: merged, or sent back by CI, an arbiter or a person; a block: borne out when a later round approves after the fix, overruled when the issue merges without one) and the `[[agent]]` id its reviewer ran as; the issue counts them by role and `[[agent]]` id. |
| Decision | an issue | A choice an agent made: the options it weighed, the one it took, why, who decided, its cost to undo (low, medium or high) and the point after which overturning it costs more. Work carries on at once; a person reads decisions afterwards and can overturn them. An arbiter's ruling is one; any other choice an agent records with `temet-work choose`, with the cost it gives. The point is the issue's merge (`docs/commands.md`). A ruling also keeps its outcome (kept at the issue's merge, or overturned by a person) and the `[[agent]]` id its arbiter ran as, none for a person's ruling. An experiment's outcome is a decision too, which the daemon records itself when the experiment ends, made by `experiment-N` (or `experiment-rule-N` for a rule's trial), with the options keep the variant and revert to the control. It is kept in the global stream, not its issue's, and loads at start even when that issue is done. |
| Message | an agent | Agent to agent, or agent to a person. |
| Event | everything | What happened, with its time, in one append-only log. State is built from events. |
| Eval case | a project | A merged issue kept so a change to temet-work can be tried on work whose answer is known: its base, head and merge commits, its diff and test paths, its text, where it stands (kept or refused for implement, with why) and its side, the working set or the holdout. A finished case never changes and takes the project's next set version. A canary copies a kept case with a test that cannot pass. The core keeps each case without its diff and text (`World::cases`), and each project whose cases a person asked for (`World::case_projects`); the store alone keeps the diff and text (`docs/commands.md`, "Eval cases"). |

## The loop an issue goes through

A group takes an issue; the refiner writes its plan; an author works on it in a work folder
and opens a pull request; CI runs on each change the author pushes, and red CI goes back to
the author; a reviewer reviews each change once CI has passed on it, in rounds, and an
arbiter settles a dispute; it merges in each repository in turn; the issue closes and the
group takes the next one. Each choice along the way is a decision a person
can overturn, and overturns change the rules agents work by.

## Where each object shows in the app

| Column | Objects |
|---|---|
| Left: spans every project | projects, groups and their agents, machines and limits, rules |
| Middle: the selected project | milestones, issues grouped by milestone, stage or group, work folders |
| Right: what was clicked | an issue's plan, pull request, review rounds and decisions; or an agent's terminal and decisions |
