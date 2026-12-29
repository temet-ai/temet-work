# Commands

`temet-work` sends one command to the running daemon and prints its reply. People and
agents use the same commands; the brief each agent starts with names the one that
reports its step done.

`temet-work` alone, run by a person at a desktop, opens the desktop app, `temet-work-app`
from beside it (or `TEMET_WORK_APP`, or `PATH`), in a process group of its own so closing
the terminal leaves the window open. An agent, a session with no display, or a machine
without the app gets the list of commands that `temet-work help` prints.

| Command | Who runs it | Accepted when the issue is |
|---|---|---|
| `temet-work status [--json]` | anyone; `--json` prints the state as data (below). The text form prints each rule's text, and each decision's question, options, reason and overturn reason, with every control character dropped but the line feed and the tab, and each later line indented 4 spaces under its row | any |
| `temet-work tidy [PROJECT] [--dry-run]` | A person can [clean up finished work](#cleaning-up-finished-work) on every machine with a matching checkout. | any |
| `temet-work read-tracker PROJECT` | A person can request a tracker sync even during a daemon hold or retry delay. If a read is in progress, it covers the request. The tracker rate limit still applies. | Any stage, for a configured project with its own tracker |
| `temet-work issue ISSUE` | anyone: the issue in full, with its text from its tracker's last sync (or one line saying why it was not read, or that it is empty), its plan, pull requests, fixes, review rounds and agents, each agent's line ending with its runtime, model and effort, the commit its work started from and the size of its manifest, and a `Steps:` section: each step with its machine and how it ended, then its runtime, model and effort, session id, base commit, brief and issue-text keys, the manifest's size in tokens (an estimate, the bytes of each file divided by four and rounded up) and each manifest file with its path, SHA-256 and size. Under `Used:`, one line for each role, runtime and model among its ended agents: how many agents, the tokens they added and, where a runtime reported one, the cost (`status --json` gives the same as each issue's `used`; a resumed agent counts only what it added over the lost agent whose session it carried on, and the section is left out when no ended agent had a reading). The review rounds are every finished round in the order they finished: its number and whether it approved or blocked, and for a block each point with the author's reply to it, or "none on record", and whether the next round kept it open or resolved it, naming that round; a point no later round judged, or whose state an older log does not hold, says so. Each later line of a check, point to fix, point or reply is indented under it, and no control character is printed. An arbiter's brief holds the last of these rounds always, and as many of the earlier ones as fit in the room the rest of the brief leaves, with a line counting those it leaves out; a last round too long for the room is cut there, with a line saying so (see "What a brief holds"). `temet-work issue` still holds every check, point to fix, round, point and reply whole. The text is the one the last sync that worked listed, so an edit in the tracker shows after the next sync (`sync_every`, 60 s unless set otherwise). An issue that is merging keeps the text of the last sync that listed it | any |
| `temet-work ask ISSUE ROLE -` | an issue agent asks its refiner, author or reviewer a numbered question | any open issue the sender works on |
| `temet-work answer ISSUE N -` | the recipient role replies to peer question N | while that question is open |
| `temet-work questions ISSUE [--before N]` | anyone reads up to 20 questions with answers, newest first | open or done |
| `temet-work tell ISSUE ROLE -` | an agent working on ISSUE tells another of its roles: `refiner`, `author`, `reviewer` or `arbiter`. Reads the message from standard input; people, investigators and agents of other issues are refused. The message waits for the recipient's turn to end, or resumes its last session when possible. A message moves no stage | any open issue, while its agents are allowed to work |
| `temet-work closed GROUP` | anyone: every issue a person closed in the projects and areas GROUP takes issues from, one `ID TITLE` line each in the tracker's order, the same issues its investigator's brief lists (as many as fit there). A close counts as a person's by the rule in `docs/configuration.md`. Each title is printed with every control character dropped but the line feed and the tab, and each later line of it indented. A group with none says so in one line, and a group the daemon does not have is refused with its name. Example: `temet-work closed watch` | no issue: any group |
| `temet-work closed PROJECT --milestone M [--days N]` | anyone: closed issues in milestone `M` (a positive integer) of `PROJECT`'s tracker repository whose `closed_at` falls in the inclusive interval from `now - N * 24 hours` through `now` (where `--days N` counts 24-hour periods, must be positive and representable, and defaults to `7`). Excludes pull requests, reopened issues, missing closure times and closures outside the window. Returns compact JSON rows in `Reply::Done` with `number`, `title`, `milestone` and `closed_at`, leaving out bodies and unrelated fields. Makes one off-loop list read on the receiving daemon and returns a reason on invalid input, service refusal or incomplete data. Wire command: `{"command":"closed_milestone","project":"watch","milestone":2,"days":7}` (`days` defaults to `7` when omitted); `closed GROUP` keeps its unchanged `{"command":"closed","group":"watch"}` form. Examples: `temet-work closed watch --milestone 2`, `temet-work closed watch --milestone 2 --days 10` | no issue: any project or area with a tracker repository |
| `temet-work called PROJECT#KEY:N` | A person can read the agents called by step N or the first result line of a command | any recorded step |
| `temet-work points PROJECT#KEY:N` | A person can list the points where a session can be copied | Claude Code or Codex session |
| `temet-work resume-agent AGENT [--at POINT]` | A person can resume an ended agent on its original machine, at the end or from a copy | requires the latest agent of its role and an available session and folder |
| `temet-work screen AGENT` | anyone: what the agent's terminal shows now | any |
| `temet-work change ISSUE [PROJECT] [--by-commit]` | anyone: each open pull request of the issue whole, read from the code host without a checkout (see "Reading code and CI") | any |
| `temet-work project-of MACHINE PATH` | anyone can look up the project of an absolute folder path on one machine | any |
| `temet-work offers PROJECT` | anyone, the available models, efforts and agent files as JSON | any |
| `temet-work docs PROJECT` | a person can list tracked documents and local instructions | any project |
| `temet-work show PROJECT PATH --on MACHINE` | a person can read a listed local instruction | a machine with a checkout |
| `temet-work sessions PROJECT` | a person can list Claude Code and Codex sessions in project folders | any project |
| `temet-work show PROJECT PATH [--at ISSUE\|COMMIT]` | anyone: a file of the project's repository, or a folder's entries, at the default branch's head, at the issue's pull request head, or at a commit | any |
| `temet-work search PROJECT PATTERN [--at ISSUE\|COMMIT]` | anyone: each line of the repository's files at that point that matches PATTERN, as `path:line:text` | any |
| `temet-work code PROJECT NAME\|FILE:LINE [--callers] [--at COMMIT]` | Anyone can read a Rust or JavaScript function or find calls to it. | any |
| `temet-work search PROJECT WORDS --issues` | anyone, matching open issue numbers from the last successful tracker sync | any |
| `temet-work ci ISSUE` | anyone: each check of the issue's pull requests with its state, and the output of each failing one | any |
| `temet-work functions ISSUE` | lists each declared function and the other open issues changing it in a shared repository | any |
| `temet-work plan ISSUE FILE` | only the refiner working on ISSUE, with the plan as YAML; `-` reads it from standard input | refining |
| `temet-work plan ISSUE --stages -` | the active refiner submits one YAML document containing the plan and the issue stages | refining |
| `temet-work ready ISSUE PULL`, or `ready ISSUE REPO=PULL ...`, with `--reply TEXT` for each point of the block it answers | only the author working on ISSUE, once the pull requests are open and the plan's checks hold; `PULL` is a number, needed the first time, and again in a repository where a person closed the pull request on record without merging, since a read in review or the merge then drops it; an issue that changes several repositories names each as `REPO=PULL`. The first ready after a block (from the review, or from an arbiter's fix ruling, where the replies answer the reviewer's last block) carries one `--reply` for each of the block's points, in their order: what the author did about it, or why not. A ready without exactly one reply for each point is refused, and the refusal lists the points and the form to use; any other ready takes no `--reply`. Each reply is kept on its point and shown with it by `temet-work issue` and `status --json`. A ready that starts a review round sets each of the plan's checks to running, since the author reports that every check holds, and the round's reviewer starts at once, while CI runs on the change; after a person's overturn has waived the review, the checks keep their state. A ready naming a pull request not on record, as after one is closed, ends that waiver and asks for the review again. Before it counts, the daemon reads the change of each pull request the issue has open once it does (those it names, and those on record that have not merged) from the code host's copy, as `change` does, and refuses the ready when any adds, edits or removes a file under `.temet-work/`, naming each such file: only a person changes a project's configuration. The daemon answers other requests while it reads (`docs/configuration.md`, "The project file"). A ready while the issue is in review is refused with what to do instead: push the fix to the pull request and tell the reviewer, which judges the new head in the same round ("Messages between an issue's agents") | working, or fixing |
| `temet-work review ISSUE approve` | only the reviewer working on ISSUE. Every check of the plan is marked passed, and every point of the round before resolved; `--failed` and `--open` are refused. The approve counts for the commit at the head of each pull request now ("Messages between an issue's agents", below) | in review |
| `temet-work review ISSUE block POINT... [--failed N ...] [--open N ...]` | only the reviewer working on ISSUE, one argument per thing to fix. `--failed N`, once for each check that does not hold, counts from 1 in the plan's order; every check left unnamed is marked passed. A block that names no check with `--failed` is advice: it is recorded with its points and counts as an approve. A block that names one goes to the arbiter at once, with no next round. On a log from before that rule (`LoopRulesChanged`), after round 1, `--open N`, once for each point of the round before that is still not dealt with, counts from 1 in that round's order: the point stays open and joins this block's points, so the author fixes it again and the next round judges it again. Every point left unnamed is resolved, and a block may consist of kept points alone. A block takes at most 300 points, new and kept together: the author replies to each, and its brief lists one `--reply` for each. A block with more is refused. The reviewer's brief and each next-round message number the checks and the round before's points this way, each point with the author's reply. A number the plan or the round before does not have is refused, and so is `--open` in round 1. On an issue that changes several repositories, a point that starts with one of them and a colon, `api: the clock handler skips leap seconds`, is stored and told to the author as `api (group/api): the clock handler skips leap seconds`, the form the issue's list of pull requests uses; any other point, and every point on an issue of one repository, is kept as written | in review |
| `temet-work rule ISSUE RULING...` | the arbiter working on ISSUE, or a person. One argument per point of the reviewer's last block, in its order, as `N upheld: why` or `N rejected: why`; a ruling that leaves a point out, or rules one twice or out of order, is refused. With no point upheld the issue merges; otherwise the author is sent the upheld points only, and once its next head passes CI the issue merges with no review after it. The ruling is sent to every running agent of the issue as a message that asks for no answer | with the arbiter |
| `temet-work rule ISSUE approve REASON` | the arbiter working on ISSUE, or a person | with the arbiter |
| `temet-work rule ISSUE fix REASON` | the arbiter working on ISSUE, or a person | with the arbiter |
| `temet-work rule ISSUE --question N -` | the arbiter working on ISSUE, or a person. Reads the ruling on question N from standard input; a question that is ruled already, one that does not exist and an empty ruling are refused. The ruling is final: it is recorded as a decision (kind: question ruling) and sent to the asker's role as a message | any open issue with question N open |
| `temet-work arbitrate ISSUE [--option TEXT ...] -` | the refiner, author or reviewer working on ISSUE. Reads the question from standard input (at most 8 KiB); the arbiter, people, investigators and agents of other issues are refused, and so is an agent that has a question open already. The daemon starts the issue's arbiter, also when its stage needs none | any open issue, while its agents are allowed to work |
| `temet-work choose ISSUE --question TEXT --option TEXT --option TEXT [--option TEXT ...] --took TEXT --why TEXT --cost low\|medium\|high` | any agent working on ISSUE, whatever its role; not a person, who decides through settings and overturns. It records a choice the agent made as a decision by that agent: the question, the options weighed (at least two, each once), the one it took, given as its text among the options, why, and what overturning it costs. The point is the issue's merge, the only point the loop has. Work carries on at once: the choice moves no stage, stops no agent and asks for no fix or merge. The reply names the decision, as `decision 1 is recorded`. A choice with no cost or another word for it is refused, naming low, medium and high, and so is one whose taken option is not among the options, which the refusal lists, one with an empty question or reason, and one with fewer than two options or an empty or repeated one. Each flag's text is the argument after it, whatever it says | any |
| `temet-work overturn DECISION OPTION REASON` | a person only; `DECISION` and `OPTION` are the numbers `status` lists (options count from 1), `REASON` is required | any, if the decision exists, the option is another than the one chosen, and the reason is not empty. What it changes depends on the issue: see below |
| `temet-work proposal RULE keep` | a person only: the rule moves to kept and ends every brief written from then on | the rule is proposed, on trial, or its trial ended and no person has answered it since |
| `temet-work proposal RULE drop` | a person only: the rule moves to dropped and leaves status and every brief | the rule is proposed, on trial, or its trial ended and no person has answered it since |
| `temet-work proposal RULE trial` | a person only: the rule goes on trial in the group that started its issue (below, "Rules on trial") | the rule is proposed, its issue was started by a group, no other rule of that group is on trial, no experiment runs on a project the group takes, and the group has merged at least `trial_issues` issues |
| `temet-work experiment start PROJECT --share N --score KEY --better lower\|higher --issues N [--spend CENTS] [--cost-percent P] [--gate ID [--replay FILE]] [--role ROLE] (--brief FILE \| --corpus NAME \| --stages FILE \| [--runtime R] [--model M] [--effort E])` | a person only: tries a variant on N percent of PROJECT's new issues, and keeps or reverts it by the score KEY once each arm has `--issues` done; the outcome is a decision a person can overturn (see "Experiments") | no issue: while no other experiment, and no rule on trial, runs over PROJECT's issues |
| `temet-work experiments` | anyone: the running and finished experiments, rule trials among them as `rule-N`, with their arms and results (see "Experiments") | no issue |
| `temet-work notices [--json]` | anyone: what waits on a person now, each with its id, version, kind and text (see "Notices"). An analyst is not told of a holdout case's issue | no issue |
| `temet-work notices dismiss ID [--expect VERSION \| --force]` | a person only, at the daemon that keeps the notice: hides it in every window until it clears. Without `--expect` the command reads the version and sends it | no issue: while the notice lasts and is not dismissed |
| `temet-work offer -` | only the analyst of a group's running analysis, once per analysis: one change to try, as JSON on standard input, with the working-set cases it expects to fix or break (see "The analyst and its offerings") | no issue: while the analysis runs |
| `temet-work analysed GROUP` | only the analyst of GROUP's running analysis: the analysis ends and the analyst's session is stopped | no issue: while GROUP's analysis runs |
| `temet-work offerings` | anyone: each change an analyst offered, with each gate it went through and where it stands (see "The analyst and its offerings") | no issue |
| `temet-work offering overturn ID GATE REASON` | a person only: `GATE` `offer` withdraws offering ID; `working` or `holdout` turns that gate's result around (see "The analyst and its offerings") | no issue: while the offering is not withdrawn; for `working` or `holdout`, once it has been judged there and before it is live |
| `temet-work steps ISSUE [--before N]` | anyone can read the issue's agent, merge and client steps (see "An issue's steps") | any |
| `temet-work text PROJECT KEY` | anyone, an analyst among them: the text kept under KEY, such as a file of a step's corpus manifest (see "A client's records and texts") | no issue |
| `temet-work refine ISSUE [--title TEXT] [--check TEXT [--proven-by TEXT]]... [--no-checks] [--send]` | a person only: a new title is written to the issue in its tracker first, and the checks the person holds the issue to are kept on it, apart from the plan. Each `--check` is one check's done-when, and a `--proven-by` right after it says what proves it. `--check` replaces the person's checks, `--no-checks` removes them all, and with neither they stay. `--send` hands the issue to a refiner now (see "Refining an issue"). One with none of the four exits 2 with the usage, and so does a `--proven-by` with no `--check` before it. The reply says what changed, and for a send which agents were stopped and which pull requests stay open on the code host | any, to save the title and checks; for `--send`, any stage before merging, with no pull request merged, while the daemon is not held |
| `temet-work hold` | a person only: until a person resumes the daemon, no issue is taken, no investigation starts, and an issue with nothing merged gets no new agent, fix, review round or merge; agents at work finish their turn (see "Holding the daemon") | no issue: while the daemon is not held |
| `temet-work resume` | a person only: work starts again | no issue: while the daemon is held |
| `temet-work pause PROJECT` | a person only: the project's automatic work stops until `start PROJECT`, and the other projects go on (see "Pausing one project") | no issue: while the project is not paused |
| `temet-work start PROJECT` | a person only: the project's automatic work starts again | no issue: while the project is paused |
| `temet-work order PROJECT [--issue N] --milestone M [--before K \| --after K]` | A person moves a milestone or an issue in its saved list (see “Moving an issue or milestone in its saved list”) | On the project owner |
| `temet-work milestone run\|pause\|resume\|stop PROJECT MILESTONE [--until STAGE] [--at TIME]` | a person only: runs, pauses, resumes or stops one milestone of a project or area (see "Running a milestone"). `--until` goes with `run` and names the last flow stage to run. `--at` sets the action for a time instead of doing it now | no issue: while the milestone's run allows it; a refusal says why |
| `temet-work milestone PROJECT MILESTONE --cancel run\|pause\|resume\|stop` | a person only: takes back the time set for that action | no issue: while a time is set for it |
| `temet-work move ISSUE STAGE [--expect VERSION \| --force]` | A person selects a name from the issue’s `moves` list (see “Moving an issue”). | An open issue before a merge write or any merged pull request. |
| `temet-work stop AGENT` | a person only: the terminal stops. For a workflow agent, no agent starts on its issue until a person runs `temet-work start ISSUE` (see "Stopping one agent") | no issue: while the agent runs, if this daemon started it and no person has stopped it |
| `temet-work warm PROJECT STAGE [--expect VERSION \| --force]` | a person only: makes the stage's warm session now, in place of the one it has (`docs/settings.md`, "Warm sessions") | no issue: while the project has `warm` on and none is being made for the stage |
| `temet-work warm PROJECT --off [--expect VERSION \| --force]` | a person only: sets the project's `warm` setting to false | no issue |
| `temet-work start ISSUE --stage STAGE` | A person starts a session, sends a fix, requests a review, runs a command, starts a merge or opens a discussion on a closed issue. | Any due stage of an open issue, or a session stage on a closed issue |
| `temet-work start ISSUE` | a person only: agents start on the issue again; the agent a person stopped stays stopped | any, while a person has stopped an agent of it and not started it since |
| `temet-work assign ISSUE AGENT` | a person only: moves AGENT, a running refiner, reviewer or arbiter of the issue's group now on another issue of the same project, onto ISSUE; the agent of that role ISSUE had is unassigned and stopped, and the issue AGENT left gets a fresh one (see "Assigning an agent") | refining for a refiner, in review with no approval in for a reviewer, with the arbiter with no ruling in for an arbiter; not while paused |
| `temet-work unassign ISSUE AGENT` | a person only: takes AGENT, of any role but the investigator, off ISSUE and stops its session at once; ISSUE gets a fresh agent of that role once it has ended, if its stage still needs one (see "Assigning an agent") | any, paused too |
| `temet-work file PROJECT TITLE BODY [--milestone M] [--depends-on ISSUE]... [--part-of ISSUE]` | a person on any configured project or area, the running investigator of a group, or the refiner of the issue named by `--part-of`, for a project or area its group takes issues from; `BODY` `-` reads it from standard input. The daemon checks the project's `issue_types`, `issue_sections` and `filed_by` from `.temet/flow.toml`. With `issue_types`, TITLE is `type: description`, and the issue's number goes in after it is filed (`docs/configuration.md`, "Issue format"). It names missing headings and supplies a known filing agent's session ID when required. Otherwise the caller must supply any required `Filed by session ID.` line. An area with no project flow has no format requirement. Each `--depends-on ISSUE` (as `project#key`, in a configured project or area) links the new issue in its tracker as blocked by that one once it is filed. A tracker that does not link issues (GitLab, Jira) gets them instead on a line `Depends on #1, owner/repo#4` at the end of BODY, which it reads them from. A link the tracker does not make is said in the reply with why and the `temet-work depend` that retries it, and the issue stays filed. The reply names the new issue, the issues it is blocked by, and the `--depends-on` a later issue that waits for it is filed with | at any time for a person, while the group's investigation runs for an investigator, or while the parent named by `--part-of` is refining. A piece inherits its parent's milestone unless one is named. For an investigator, the milestone is the last in the group's list when none is named; one the group does not take is refused, and a group with no milestones files with none. A title an open issue of that project already has, whatever its type and number, is refused, and so is the title of an issue a person closed in that project (one the loop did not close after its merge, with none of its pull requests merged); the reply names the issue |
| `temet-work investigated GROUP` | only the investigator of GROUP whose investigation is running: the investigation ends and the investigator's session is stopped | no issue: while GROUP's investigation runs |
| `temet-work depend ISSUE ON [ON...]` | a person, the refiner or author working on ISSUE, or the running investigator whose investigation filed ISSUE (to retry a link its filing could not make): links ISSUE in its tracker as blocked by each ON (`project#key`, in a configured project or area), one after the other. A link holds ISSUE's author start until the issues it waits for are done, and changes nothing once its author has started. The world has each link as soon as the tracker has made it, not at the next sync, and a sync whose list lacks it keeps it until a list includes it or ten minutes have passed, so a list read before the link cannot drop it. An ON it waits for already is left as it is, and a depend that adds none answers that nothing changed. ISSUE itself as ON is refused. The reply names the links made and, for each the tracker did not make, why; a depend whose links all failed is refused. GitHub makes the link, and one it has already counts as made; GitLab and Jira say they cannot | any stage but done |
| `temet-work set TARGET [--role ROLE] KEY VALUE` | a person; a refiner for the task level of the issue it refines, except `runtime`, `runner`, `permission`, `ci`, `investigate`, `setup`, `brief`, `webhook_channel` and `notify`, which only a person sets; a refiner's `model` and `effort` are recorded for the author, and refused for another role. `runtime`, `model` and `effort` are taken for one issue only, since otherwise they come from the groups' agents. `--role` is for the settings that take a role (`docs/settings.md`, Roles) | any for a person; refining for a refiner |
| `temet-work unset TARGET [--role ROLE] KEY` | the same, `--role` included | any for a person; refining for a refiner |
| `temet-work settings TARGET [--role ROLE] [--json]` | anyone | any |
| `temet-work add [FOLDER\|REPOSITORY] [--start] [--ask] [--path PATH] [--id ID] [--authors N\|main] [--group GROUP] [--does STAGES] [--agent AGENT] [--runtime RUNTIME] [--model MODEL] [--effort EFFORT] [--no-group] [--create OWNER/NAME [--public]] [--print] [--config FILE]` | a person: adds a project whose repository exists. It reads what the repository says, takes defaults for the rest, opens a pull request adding `.temet-work/config.toml` when the default branch has none, and writes the project's entry into the machine file (see "Adding a project"). It needs no daemon; one that answers is sent the project when `add` asks nothing | no issue |
| `temet-work project remove\|set ID`, `group add\|remove\|set ID`, `agent add\|remove\|set ID`, each with `key=value` words | a person: changes the machine's projects, groups or agents as an edit of the machine file, which the daemon checks as it checks a save, applies and writes back (see "Changing what the machine runs") | no issue |
| `temet-work new REPOSITORY [the flags of add]` | a person: makes the repository on the code host, commits `.temet-work/config.toml` in a new checkout as the repository's first commit and pushes it, and writes the machine entry (see "Adding a project"). It needs no daemon | no issue |
| `temet-work check [--config FILE]` | anyone: [checks the files, runner, GitHub token, runtime sign-ins and database](#temet-work-check) without a daemon. Exits 1 on failure and 2 on a wrong command line or an unreadable machine file | no issue |
| `temet-work health [--wait SECONDS]` | anyone: says whether the daemon answers, trying for up to `SECONDS`; prints the daemon's readings, session requests, review rounds, allocated worktree space and open health or client problems (docs/configuration.md, "Health readings and their budgets"); and, on the daemon's machine, how often the daemon started in the last 10 minutes and why its last start failed, from the start records `temet-workd` keeps beside its event log (`starts`). It exits 1 when the daemon does not answer, a reading is over its budget, a health or client problem is open, or the daemon started 5 times in those 10 minutes since the last install, the number at which systemd stops it, so an install or a session can check it. The socket command is `{"command":"health"}`, which replies with `readings` and every problem | no issue |
| `temet-work daemon-failed [--config FILE]` | `temet-workd-failed.service`, which systemd runs when it stops starting the daemon: posts one message to each distinct `notify` address of the machine file's projects, saying the daemon on this machine stopped, how often it started and why its last start failed. It exits 1 when the file names no address or a post failed | no issue |
| `{"command":"report_problem","project":P,"key":K,"problem":LINE}` on the socket | a person, or an outside client with the person token: lists `LINE`, cut to 300 characters, as the problem `client: P K` until the same key is sent with no `problem`, or for 30 minutes after it was last sent. `K` is 1 to 100 of `A-Za-z0-9._/@:-` | no issue |

## Who may run a step

`plan`, `ready`, `review` and `rule` are steps. The daemon checks the sender before the
issue's stage, so a wrong sender is told whose step it is, not what stage the issue is at.

- An agent may run a step only if it has the role whose step it is (refiner for `plan`,
  author for `ready`, reviewer for `review`, arbiter for `rule`) and works on that same
  issue. An id the daemon did not start is refused too. The refusal names the step and
  its owner, for example: `plan for radar#44 is the refiner's: refiner-3 is working on it;
  you are author-2`.
- A person may run `rule` only. A ruling is a final judgement a person can take over, and
  it is recorded as a decision made by `person`. A person running `plan`, `ready` or
  `review` is refused with the owning role named: those would skip the work an agent is
  there to do. To get a stuck agent moving, a person rules or changes settings with `set`
  and `unset`.
- `status` (with or without `--json`), `issue`, `closed` (both `GROUP` and `PROJECT --milestone M [--days N]`), `screen`, `change`, `show`,
  `search`, `code`, `ci`, `settings`, `experiments`, `offerings`, `steps` and `text` are open to
  anyone and change nothing, but an analyst is refused the holdout, the hidden tests and the
  scorers in them (see "The analyst and its offerings"). `set` and `unset` keep their own
  rule, in the table.
- `choose` is not a step: any agent working on the issue may record a choice on it. An
  agent working on another issue is refused with the issue it works on, and so is an id
  the daemon did not start. A person is refused too: a choice recorded as a person's would
  have that person overturn themselves.
- A person may send `file` on a configured project or area. A named milestone must be
  open or named by an issue there. Omit it to file without a milestone. The optional
  `labels` array gives names. GitHub sets them at creation. Other trackers file without
  them and the reply lists the omitted labels. The same title and dependency checks apply
  to everyone. A running investigator files for its group. Only the parent’s refiner
  may file a piece with `part_of`. Only the running investigator may send `investigated`.
- `offer` and `analysed` belong to a group's running analyst, which works for its group and
  on no issue. A person, another agent, or an analyst whose analysis has ended or that has
  said it is done is refused with the reason. `offering overturn` is a person's.
- `depend` is a person's, the refiner's or author's working on the issue it links, and the
  running investigator's on an issue its investigation filed. Any other agent is refused with
  the role and issue it has.
- `hold`, `resume`, `pause`, `move`, `refine`, `stop`, `start`, `assign`, `unassign`,
  `experiment start` and `offering overturn` are a person's alone, as `overturn` and
  `proposal` are. An agent is
  refused, even with its own secret: it finishes its step, a refiner sends its plan with
  `plan`, and a person stops agents from a shell outside any agent's terminal.
- After a person moves an issue or sends it to a refiner, a step from an agent that started
  before the move or the send is refused, and so are its `choose` and a refiner's `set`,
  with a reason that names it: `plan for radar#44 is refused: a person moved radar#44 to
  new after refiner-3 started, so its step is over and its session is being stopped;
  refiner-5 is working on it now`, or `... a person sent radar#44 to a refiner after
  refiner-3 started ...`.
- An agent a person unassigned from an issue, or moved from it to another, is refused every
  step on that issue from then on, with the reason. A moved agent runs the steps of its role
  on its new issue; a moved reviewer judges once its brief has reached it.

## Messages between an issue's agents

`temet-work tell watch#12 author -` reads a message on standard input. The recipient
hears the sender's role and id, the message, and the command to reply. Each role's brief
names the other roles on its issue and asks it to clarify uncertainties, answer questions,
and share changes that affect their work. Findings still belong in notes; messages do
not replace `plan`, `ready`, `review` or `rule`.

A `tell` holds at most 64 KiB. Put a longer finding in a note and send a short message
pointing to it. A resumed session starts with the oldest pending message; the others
wait for its later turns, so the initial prompt stays within its size limit.

A message reaches a Claude Code agent that is in the middle of a turn before its next model
request, when it has made a batch of tool calls; for any other agent it waits until the
current turn ends. If that role has ended and
its stage needs no agent, the daemon resumes its last session on the same machine and
in the same folder, with the same runtime and model, to answer. That agent is not
reminded and its end consumes no start; it stops after its turn with no pending message.
A session that cannot resume is refused with a reason and a suggestion to write a note.
A person's stop, move or unassignment is respected.

If the runner is unreachable, delivery waits 30 seconds, then 60 seconds, and
stops after the third failed attempt. Terminal reports do not reset those delays.
An error that may have delivered the text stops immediately to avoid sending it
twice. The issue's message records the failure; Problems names the issue, agent
and reason. Restart the agent after fixing the runner. A busy agent waits for its
turn normally and does not use those attempts. An input box holding a draft is
checked after 30 then 60 seconds; after three holds, checks pause until the person
sends their input or the agent is restarted.

A review round is settled inside the round. The reviewer tells the author each point and
the fix it has in mind before it blocks, and asks for a fix the author would leave for a new
round to be pushed now. The author pushes it to the pull request and tells the reviewer what
changed, by point; it runs no `ready`, since the issue is already in review. A commit pushed
during the review, by the author or by anyone else, keeps the round:
while CI runs on the new head, the reviewer is told `The author pushed <commit> during this
review: judge what changed since <commit it last heard of>, then give your verdict.`, each
commit by its first 12 characters, and only then is its verdict taken. Until then it is neither
reminded nor stopped. Several commits pushed while the reviewer is busy leave one message
waiting, for the newest. An approve given while CI runs is taken, and the issue merges once CI
passes. When CI fails after the reviewer was told of the head, the issue goes back to its
author in the same round, an approve given on it does not count, and the review runs again at
the next `ready`. The reviewer's session is resumed for it when it can be. A reviewer that
approved an earlier commit is told `You approved commit <commit>, and the commit there now is
<commit>.`, reads only the commits since with `temet-work change ISSUE --by-commit`, and gives
a new verdict. A rebase replaces the branch's commits, so after one the approved commit is not
listed and the patch since it also holds what the default branch gained. A reviewer that
starts fresh reads the whole change. When CI fails before that, the author is told the failing checks as a fix,
without a `ready` to run, and is waited on, reminded and stepped up the escalation ladder as a
fixing author is, while the issue stays in review. A commit pushed after the approval, which
the merge finds before it merges, takes the approval back in the same round. The reviewer blocks
only with the points still open once the author has answered each one, by pushing a fix or
saying why not.

`temet-work issue ISSUE` lists messages in full with the sender, destination role and
whether an agent heard them or delivery failed. `status --json` includes each issue's
`messages`, with text cut to 1,000 characters and `cut` marking that. A sender's idle
reminders pause while the recipient works on an unanswered message and restart when
an answer arrives or the recipient stops working. Crash retry limits still apply.

### Asking for a numbered reply

An author can ask the refiner about the plan. If this is the first peer question on
the issue, the daemon assigns it number 1. The refiner sees that number and the
command to answer it.

```sh
printf '%s\n' 'Which gate should the night watch cover?' | temet-work ask watch#12 refiner -
printf '%s\n' 'The west gate.' | temet-work answer watch#12 1 -
temet-work questions watch#12
```

Only agents working on the same issue can send these commands to each other.
The recipient must be another role, one of `refiner`, `author` or `reviewer`.
Use `arbitrate` for a ruling. Each body takes up to 8 KiB of cleaned text.
For longer context or a session that cannot resume, write a note.

Both commands return once the daemon records and queues the message. The receipt
gives the question number. Delivery uses the same hook, terminal and session
resume paths as `tell`. The answer goes to the asker's role on the original issue,
even when a new agent has taken over. Each question accepts one answer from the
role it addressed. A `tell` leaves numbered questions open. Neither command
changes the stage.

Idle reminders pause while the asker's role has any open peer question. This
also cancels a reminder waiting to retry a busy terminal. The usual
interval starts again after the last answer is recorded or the question closes
without an answer. A permanent delivery failure closes it, as does a recipient
finishing its response turn or leaving after receipt without answering. A failed
reply delivery leaves the answer available to read.

`questions` prints each body in full with delivery state and any closure reason.
The next command, for example `temet-work questions watch#12 --before 24`, starts
with question 23. An answer leaves its question in the same place. The full view
and a followed issue's `IssueDetail` include the newest 20 in `peer_questions`.
Each body shows up to 1,000 characters, with `cut` set when more follows.

## Questions to the arbiter

An agent that cannot go on without a decision it may not make runs `temet-work arbitrate
watch#12 --option "widen schema/" --option "leave it" -` with the question on standard
input. The question is recorded on the issue, and the issue needs an arbiter until it is ruled: the daemon starts one as it does for a
disputed review, and its brief lists each open question with its number and the command
`temet-work rule watch#12 --question N -`. The ruling is final. It is recorded as a decision a person may overturn, sent to the asker's role as
a message, and shown by `temet-work decisions` as `(ruling on question N)`. The asker's
reminders pause until the ruling arrives. The reminder text names `temet-work arbitrate`.

When an agent is reminded and nothing of its issue has moved since its previous reminder
(no note, no message that is not a ruling, no decision, no question an agent asked, no new
head of a pull request), the daemon reads its terminal once and puts the end of its last
reply to the arbiter as a question, instead of reminding it again. That applies to a
refiner, author or reviewer, once for each stretch of no movement: a role whose earlier
question of this kind was followed by no other movement is reminded and stopped as
before. A read that fails raises no question and leaves the reminder. The arbiter is
never asked about.

In this repository, `scripts/scope --add FOLDER --ruling N` adds a folder to the branch
`issue-N`'s folders for a session, when decision N is a ruling on a question of
`temet-work#N` that no person has overturned, as `temet-work decisions` lists it. Without
`--ruling`, with a decision that is not such a ruling, and for a path that is not one folder,
it refuses. The engine never widens a branch's folders.

## How the daemon knows who sent a command

The daemon starts every agent with two variables: `TEMET_WORK_AGENT`, the agent's id, and
`TEMET_WORK_AGENT_TOKEN`, a random 256-bit secret of the agent's own. `temet-work` and
`temet-work mcp` send both with every command. The event log keeps the secret's SHA-256
digest, so agents that were running before a restart keep working after it; the secret
itself is in no log, reply, status or issue text.

- A command that names an agent, a read included, is refused unless it carries that
  agent's secret. The refusal names the agent and says what was wrong: no secret, a wrong
  one, another agent's, or an id this daemon did not start. A command that names an agent
  whose session has ended is refused too. An agent started before agents had secrets has
  no digest in the log and is taken by its id until it ends.
- A command that names no agent is a person's. It may read from anywhere. A command that
  changes something (`rule`, `overturn`, `proposal` with `keep`, `drop` or `trial`,
  `experiment start`, `hold`, `resume`, `pause`, `move`, `refine`, `depend`, `stop`, `start`,
  `assign`, `unassign`, `set` and `unset`) is refused when it carries an agent's secret, and
  done only when it carries the person token. This holds on the local socket, through
  `temet-work relay` and over TCP, on Linux and on macOS; the daemon reads no process.
- A secret another daemon issued does not count, so a second daemon, and the tests, work
  from inside an agent's terminal.

The person token is 256 random bits as 64 hex digits in
`$XDG_CONFIG_HOME/temet-work/person-token`, else `~/.config/temet-work/person-token`,
mode 0600. The daemon makes it when it starts and the file is missing, and never replaces
one. It is a separate file from the TCP token (`temet-work token`), because an agent that
reaches the daemon over TCP holds the TCP token, and holding it must not make anyone the
person. `temet-work` decides what to send, in this order:

- with `TEMET_WORK_AGENT` or `TEMET_WORK_AGENT_TOKEN` set, no person token: a request is an
  agent's or a person's, never both;
- with `TEMET_WORK_PERSON_TOKEN` set, its value; set and empty, no token, and the file is
  not read. The daemon sets it to empty in every agent's environment, so an agent that
  unsets its two variables still sends no token, under a terminal or not;
- with it unset, the file, when standard input is a terminal;
- otherwise no token.

So a person at a terminal needs no variable. A script a person runs sets
`TEMET_WORK_PERSON_TOKEN` for that command or that script. Never export it from a shell
profile (`~/.zshrc`, `~/.bashrc`): an agent's shell tool reads the profile too, and the
profile's value takes the place of the empty one the daemon set, which gives the token to
every agent. `temet-work mcp` sends `TEMET_WORK_PERSON_TOKEN` when its own environment
holds it and reads no file. The desktop app reads the file for each command it sends.

A refused command says what was missing: `hold is a person's command and the request
carries no person token: an agent may not run it; a person runs it from a terminal, or with
TEMET_WORK_PERSON_TOKEN set`. A token that does not match the file is refused with `it is
not the token in the daemon's FILE`, and a file the daemon cannot use (missing, empty, or
open to others) with the reason, naming the file. `temet-work token --person` makes the
file when it is missing, and `temet-work token --person --new` replaces it; the next
command needs the new token, with no restart.

Agents run as the same user as the daemon, so this does not stop an agent that:

- reads the person-token file on purpose, or unsets its variables and
  `TEMET_WORK_PERSON_TOKEN` and runs `temet-work` under a terminal, on a machine that holds
  the file. Only running agents as another user or in a sandbox would stop that;
- reads another agent's secret from that agent's environment (`/proc` on Linux) and sends
  it: it passes as that agent;
- edits the daemon's files or its event log;
- sends text to another agent's terminal through herdr-core (`hc send`, `hc keys`): it
  acts as that agent. A line starting with `!` runs as a shell command in that agent's
  shell, with its secret, and plain text is a prompt that agent acts on. `hc send` run
  from a terminal puts an `<hc from="…">` tag before the text, which unsetting
  `HC_TERMINAL_ID` leaves out. Terminals carry `group`, `issue` and `role` labels, so one
  such as the terminal of `reviewer-3` on `watch#12` is easy to find;
- types into a person's terminal.

On a machine without the person-token file, such as another machine where only agents
work, or AgentCore, an agent has no way to run a person's command. Copy the file only to
machines where a person works.

An agent on another machine sends its secret through `temet-work` on that machine, so
that machine needs a build that sends it: install the same one there as on the daemon's
machine.

`ISSUE` is `project#key`, such as `radar#44`. A plan file looks like this:

```yaml
checks:
  - done_when: Signing in from radar stores a user token that outlives a restart
    proven_by: cargo nextest run -p radar-slack sign_in, then restart radar and open a channel
```

`TARGET` is `global`, an area or project id, a milestone as `project:Milestone name`, or an
issue. `ROLE` is refiner, author, reviewer, arbiter or investigator; without it a value is
for every role. `settings` lists every setting in effect there, each with the level that
set it (`task, set by refiner-3`, `built in`); `temet-work issue` shows the same for the
role at work on the issue. `KEY` is a setting's name, or `model.<runtime>`
(`model.codex`) for the model of one runtime's agents; a plain `model` is recorded as the
global runtime's `model.<runtime>` outside a task, or the issue role's runtime at a task,
when it is set; the reply names that key. A value of
the wrong kind, an unknown key, a runtime or runner the build lacks, a `model.<runtime>`
for such a runtime, a plain `model` outside a task where that scope and role run a runtime other than
the global one, or `set` of a setting at a level that never reads it (`sync_every` and
`investigate` on an issue or a milestone) is refused with the reason, and the command
exits 1. `unset` does not check the level, so a person can take away such a value that an
older log holds.

Run `temet-work settings watch#12 --role author --json` to compare each setting with
its default. The MCP `settings` tool accepts `"json": true`. Both return an ordered array
with one row per applicable key. For example, a reminder set on a project can appear
on its issues as follows.

```json
{"key":"remind_after","value":15,"default":10,"source":{"level":"project","scope":"watch","by":"person"}}
```

`value` and `default` keep their type (number, boolean or string). A missing value,
default or source is `null`. The default comes from the build or the default flow file
before any overrides. `source.level` identifies the winning level. Scoped settings include
`scope` and `by`. Other sources can name an agent and group, an experiment, an escalation
round or a flow file and stage. A `workflow` source names the issue in `scope` and
the stage in its own workflow in `stage`. A task uses the author for agent choices
unless you name another role.

For a project, its milestones and issues with a resolved repository, the final rows
show `branch`, `worktrees`, `agents`, `build`, `test`, `check` and `setup`. A `flow`
source means the applied `.temet/flow.toml` supplies the value. Change it in a commit.
Inherited facts have a `built_in` source. The project setting for `setup` applies
when the file omits it.
The daemon reads its existing state. It does not fetch files or run these commands.

A person can override one issue's stage role with `set ISSUE --role ROLE runtime|model|effort VALUE`.
The issue's values take precedence over its group's agent; working and fixing share the
author role. A plain `model` binds to that role's current runtime. `unset` restores the
inherited value. `set ISSUE --role ROLE brief TEXT` keeps up to 4,096 UTF-8 bytes of added
instructions for that issue's next start of the role. It changes no running session.
Agents may set neither runtime nor brief.

The followed issue detail carries `choices`, the four stage roles' effective values
with each field's `source` and local `version`, and `offers`, the build's runtimes
with model patterns and efforts. Issue lines omit `choices` and `offers`.

A refiner may add task-level settings to its plan, other than those only a person
sets: `runtime`, `runner`, `permission`, `ci`, `investigate` and `brief` (`docs/settings.md`, "Setting them"), and other than
`sync_every`, which no task reads. What it sets is recorded as set by it. Its `model` or
`model.<runtime>`, from the plan or from its `set`, is for the author only: the models of
reviewers, arbiters and refiners are a person's to set, and a person's `set` on the issue
with no role overturns the refiner's value. A plan with settings:

```yaml
checks:
  - done_when: ...
    proven_by: ...
settings:
  model: opus
  starts: 5
```

A plan for a fix can name the test that shows the bug with `bug_test`: the shell command
that runs only that test, run with `sh -c` in the first repository's work folder. A command,
not a test name, since the daemon serves many languages. An empty one is refused. Before
each review round the runner part runs it at the merge base and at the head the ready
read, holding the machine's build slot, and the reviewer's brief says whether it passed or
failed at each and whether it shows the bug: it fails at the merge base and passes at the
head. The test files the change adds or edits go to the merge base with it, so a new test
can fail there. It runs only in a worktree or a clone that is clean and at that head, never
in a person's own checkout, and the folder is put back on its branch after. Where it cannot
run, the reviewer is told why; the round starts either way, and the reviewer decides.

```yaml
checks:
  - done_when: ...
    proven_by: ...
bug_test: cargo nextest run -p watch rota_rings_at_midnight
```

The reviewer's brief also lists the tests the change removes or skips and the assertions it
removes, which the ready check reads from the pull request's diff (`docs/architecture.md`,
the `codehost` row).

#### A plan that changes nothing

When the refiner finds that nothing needs to change, the plan says so with `change: none`
and gives the reason in `finding`, as Markdown of at most 32,000 bytes:

```yaml
checks:
  - done_when: ...
    proven_by: ...
change: none
finding: |
  The clock already strikes on time.

  Tuesday's log shows it.
```

The two keys go together, and a plan with neither works as before. The daemon refuses
`change: none` beside `bug_test` or `repos`, on an issue with pieces or a pull request,
and where the workflow has no merge stage or no review between the plan and the first
worktree stage.

The plan review judges the finding, in the readers folder. A block, or an arbiter's fix,
sends the issue back to the plan as it does for any plan. After an arbiter's fix, a new
plan passes without another review only if the old and the new plan both say
`change: none`, or neither does. An approved finding gets no author, worktree or pull
request. The worktree stage and the stages after it show as skipped, apart from the merge
stage, which posts the finding on the issue as one comment and then closes the issue in
its tracker. `merged_by` and the merge check do not apply. The merge stage waits for the
issue's dependencies, a hold and the milestone's run as any other does. The closed issue's
`close_kind` is `closed_with_finding`.

Under `workflow ISSUE wait`, or `--until plan-review`, the approved finding waits. A person
closes the issue with `temet-work start ISSUE --stage merge`, which leaves the workflow as
it is. The command is refused, and the stage row says why, while the finding is not
approved, while a dependency is open and once the close has begun. A close that has begun
goes on when the workflow is set to wait, and overturning the approval stops it only until
the comment is sent. An issue with a finding moves only to the plan, or to the merge once
the finding is approved.

Problems names each write the tracker did not take. A comment it refused, because the
issue is missing or the sign-in is not allowed, is sent again after `sync_every`, and so is
a close it refused. The comment is never repeated once the tracker took it, also after a
restart or on another machine. When the answer to the comment was lost, as after a timeout,
the daemon cannot tell whether it is on the issue and sends nothing more. Check the issue
in the tracker, add the finding if it is missing, and close it there. The next sync takes
the close in.

A command for an issue at another step is refused, with the step the issue is at. The
command line exits 0 when the daemon did it, 1 when the daemon refused it, and 2 when the
command was not understood or no daemon answered. It also exits 2 when its
output cannot be written, and says why on standard error. A reader that stops reading
early, as `head` does, is no such failure: the command line says nothing and exits 0.

Under Issues, `temet-work status` shows each open issue's flow stage and round, as in
`watch#12  implement, round 2  A night shift rota`. A planned issue waiting for an author
says `implement, round 1, waiting to start`. An arbiter working on the second review
appears as `review, round 2, with the arbiter`. These are the default names. A project
with its own `.temet/flow.toml` uses the names in that file. An issue awaiting planning
says `new`.

Under Machines, `temet-work status` lists free disk space, the disk limits, which
of them holds the machine and the issues waiting for it, session and command limits,
holders and accepted projects. Waiting names the machine and holders when an issue
needs a place. Use `temet-work machine set NAME KEY VALUE`
to edit a machine with the version the command reads. For example,
`temet-work machine set pseudopolis sessions 4` admits four agents at once.
See [Session and command slots](configuration.md#session-and-command-slots).

Each issue in `status --json`, `watch` and `watch_summary` includes `workflow_stop_state`.
The value is `none` without a matching stop, `going` while work up to the stop is due
or running, `at` when the named stage has finished, and `past` if a recorded execution
lies outside the stop. Clients can treat an unfamiliar value as `unknown`. The optional
`workflow_stop` names the matched stage. These fields and the waits travel on the issue
line even before a client follows its detail.

Each issue in the view has a `waits` list. Each entry has a `kind` and the `words` to show.
An empty list means the daemon has no reason to report. A client can read older replies
with a single string or `null`. Several reasons can apply at once.

| Kind | What keeps the issue waiting |
| --- | --- |
| `workflow_stop` | “stopped at STAGE” means the next stage lies outside the saved stop and its prerequisites. |
| `workflow_manual` | “paused” means no stage of the issue starts until a person sets its workflow to run or starts the stage. “STAGE waits for a person to start it” means the issue's own list marks that stage `started_by: person`. |
| `stage_failed` | “STAGE failed after the merge; start it again once the cause is gone” means the issue is merged and stays open until that stage passes. See [Running one command](#running-one-command). |
| `held`, `stopped`, `milestone` | The daemon is held, a person stopped the issue or the milestone run limits its progress. |
| `out_of_scope`, `no_group` | The group no longer covers the issue or no group does its next stage. |
| `person_intake`, `person_merge` | A person must take in an outside issue or merge a pull request. |
| `blocker` | An open dependency holds up an author. The words name the path to it. |
| `branch_in_use` | Another folder has the selected branch checked out. The words name both, for example `branch issue-12 is checked out in /work/watch`. Switch that folder to another branch to release it. |
| `slot`, `disk` | A machine has no free build slot or too little disk space. The words name the machine and the slot holders or the free space and limit. |
| `bug_test`, `main_red` | The review needs a bug test result or a check on the default branch failed. |

`open_blockers` lists direct open dependencies from `depends_on` by id. `dependency_chain`
follows those links through open issues, nearest first, each once. Every entry has an `id`
and a loop `stage` such as `working` or `fixing`. Until a dependency first syncs, its stage is
`null`. A completed issue ends a path. An empty chain may be omitted. A split issue's open
pieces can also hold up the author and appear in `waits`.

`temet-work status --json` sends the `view` command (`{"command":"view"}` on the socket)
and prints the reply as indented JSON: projects with the web addresses of their issues and
code, milestones, groups, the issues that are not done and the count of done ones, agents,
decisions and problems (`crates/view/src/view.rs`; what it carries is listed in
`docs/privacy.md`). Issue ids are `project#key`. Each issue's `stage` is the flow stage name
or `new`. Its `stage_text` gives the line shown by status, including the flow round.
The `loop_word` field distinguishes states such as `ready`, `working` and `fixing` within
one stage. The `round` field counts the latest review round, zero before the first review.

A project's `stages` list its stages in dependency order. Each has a `name`, `kind`
(`session`, `review`, `merge` or `run`) and the flow's `color` if set. An issue's
`column` names the stage that holds it on the board. A new issue starts in the first
column. The field is absent if the issue has no column in the project flow.

Each project stage and issue stage row has a numeric `column`. Roots use 0.
Each other stage sits one column beyond its deepest predecessor. Two reviews
that both follow `implement` share a column. Their rows list `["implement"]`
in `after`, which gives the direct predecessors even when the flow file
omits the key. Root rows omit `after`. While stages run together, `stage_text`
lists them all and the issue's `column` names the first active stage.

An issue's `status` is `new`, `busy`, `waiting`, `blocked` or `done`. A closed issue
record can carry `close_kind` (`merged`, `closed_with_finding` or `closed_by_person`).
The open issues in the view omit it. An issue's `stages` gives one row per flow stage
with its `stage` name, `state`, `look` and `round`. The look is `done`, `next`,
`working`, `waiting` or `needs_person`. The state distinguishes `idle`, `blocked`,
`errored` and `stopped` as well. Round zero means the stage has yet to run or has no
round counter. A row can also include `agent`, `runtime`, `model`, `sent_back_from`
and the flow's `color`. Run groups carry the flow stage name from their recorded
steps. A row's optional `history` gives the loop phase used to match older replies.

Each entry in `moves` can be passed directly to `temet-work move`. The list is
empty when no move is allowed. Agent states have a fixed word and the text form's
words. Check states are `passed`, `running`, `waiting` or `failed`. Review points are
`open` or `resolved`. Decision options are numbered from 1.
Times, such as when an issue last changed, are milliseconds since 1970, and due dates are
`YYYY-MM-DD`; a value temet-work does not know, such as a due date the tracker does not
give, is `null`. `--json` on any other command is refused
with the usage; inside a value, a title, a body, a review point or a reason it is a word
like any other.

A front end follows the view instead of asking for it again and again: `watch`
(`{"command":"watch"}` on the socket) is answered as `view` is, and the connection then
carries a new `view` reply each time the daemon's state or its problems change, and nothing
while they do not. Each follower's first view is built for its own request; the views after it are built once and sent to every follower. A follower that reads
slowly gets the latest view, not each one in between. The desktop app follows the view this
way; the command line has no `watch`. Between the views, a follower is sent a `workflow`
reply holding the one workflow each time a client sets an issue's workflow (see "An issue's
workflow"), and a `steps` reply holding the one step each time a step is started, changed,
ended or lost, and every step of the issue each time steps are imported (see "An issue's
steps"; none when the daemon keeps what mike holds of a step's session or that its outcome was
sent), and a `notes` reply holding the one note, with its text and step, each time a note
is written (see "Notes on an issue"), whichever daemon on the database kept it. A follower
keys notes by their id. A follower
so slow that it misses one
has its connection closed, and follows again from a new view.

`watch_summary` (`{"command":"watch_summary"}`) follows a summary of the view instead of the
whole of it, for a front end that shows every project and opens one at a time; the desktop
app follows this way. The answer is `{"reply":"changed","version":N,"changes":[...]}`, and
each later change on the connection is another `changed` reply with only what changed. A
change is `{"put":ITEM}` (an item's new value, new or not) or `{"gone":KEY}`. An item sits at a
key: `"daemon"` (whether the daemon is held, since when, its own machine's name as
`own_machine`, which machines, agents and steps carry, the time of its last timed event,
how many issues are done, the outcome counts), `"problems"`, `{"project":ID}` (the project, how
many open issues are at each stage, its milestones, its issues with an agent on them or stopped,
and the decisions waiting on a person), `{"group":ID}`, `{"agent":ID}`, `{"issue":"project#key"}`
(the issue's line, including its status, board column, `waits`, `open_blockers` and decision counts) and
`{"detail":"project#key"}` (the issue's stage rows, dependency chain, choices, runtime offers, notes, steps,
messages, reviews, checks, use and decisions). The project item includes its ordered flow
columns. Its at-work lines include their status and board column. Its `attention` lists the issues
that need a person (`kind` is `stopped`, `waits`, `blocked` or `errored`), the one holding most others up
first, then the one to start next (`next`): an issue no agent is on that waits for nothing but a
held daemon or room on a machine. Each entry gives `issue`, `title`, `milestone`, `stage`, `agent`,
`holds`, how many open issues wait for it, and `version`, which a start of its stage names in `expect`. Each notice sits at `{"notice":ID}` ("Notices", below). The first answer holds
the summary keys. It omits `issue`, `detail` and `list`. The daemon builds the view at most once a second and
sends each connection the changes to the items it holds.

The project carries `tracker_id` alongside its `tracker_name`. Each milestone's `listed`
says whether the tracker lists it as open. The project's `writes` array contains pending
issue and milestone creations and those finished in the last hour. Each entry gives
`id`, `project`, `kind`, `title`, the milestone name or null, and `state`. A `done`
entry adds the number in `made`. A `failed` entry adds the reason in `why`. The summary
omits bodies, descriptions, labels and issue writes with only a numeric milestone.
An empty array may be absent.

On the same connection, `{"command":"follow","what":{"project":"watch"}}` also sends the
`issue` items of that project, and `{"command":"follow","what":{"issue":{"project":"watch","key":"12"}}}`
the `detail` item of that issue; each is answered with a `changed` reply holding them, and
changes to them follow. `unfollow` with the same `what` answers with a `changed` reply of removals
for what had been sent and stops sending it. A connection that follows nothing is sent no issue.
A line that is not `follow` or `unfollow` is refused. Workflow, step, note, record, text and
lease news are sent to `watch` followers only. Command progress goes to both watch forms.

### Notices

A notice tells of one condition that waits on a person, from when it began until it clears:

| `kind` | What it tells |
|---|---|
| `start_failed` | An agent's terminal did not start. It clears when a later start of the same role, stage and reviewer seat is up, or when the issue no longer needs that agent |
| `stage_held` | A person stopped the issue, its workflow stops or waits for a person before the next stage, an outside issue waits to be taken in, or a pull request waits for a person to merge it. Issues that wait for another issue, a slot, a check or a paused milestone give none |
| `flow_file` | A project's `.temet/flow.toml` cannot be read or has a problem. It clears when the file reads or is removed, or the project leaves |
| `problem` | Any other line of the Problems list, except unheld pulls and worktrees, the notify part's own line, and a start that only waits its turn. For a failed issue summary it leaves out what the program wrote |
| `schedule_failed`, `schedule_missed` | A scheduled run failed or was missed |

The id stays the same while the condition lasts, through a daemon's restart and when another
daemon takes the work over. A condition that comes back after it cleared gets a new id. The
`version` grows with each change. `project` and `issue` are there when the notice is about
one. `text` is one line of at most 300 characters. A problem line whose numbers alone change,
such as a count of failed attempts, is no change.

Both watch forms carry the notices. `watch` sends a `changed` reply with every current notice
after its first view, or nothing when there is none. `watch_summary` has them in its first
answer. After that each kept change is one `changed` reply on both, in the order the
changes were kept, however seldom the view is built:

```jsonl
{"reply":"changed","version":7,"changes":[{"put":{"notice":{"id":"5f0c1a2b3c4d-3","kind":"start_failed","project":"watch","issue":{"project":"watch","key":"12"},"text":"watch#12 author did not start: cannot reach herdr-core","version":1,"began_ms":1797240111997}}}]}
{"reply":"changed","version":8,"changes":[{"gone":{"notice":"5f0c1a2b3c4d-3"}}]}
```

A notice that ended and one that was dismissed are both `gone`. The outer `version` counts the
notice changes this daemon sent. A connection that falls 1,024 changes behind is closed. It
starts again from the notices that last then, and does not hear of those that began and ended
in between.

`temet-work notices dismiss ID` sends
`{"command":"dismiss_notice","id":"5f0c1a2b3c4d-3","expect":1}`. A version that has changed is
refused with the current one, and the command line does not send it again. The notice stays
hidden, also when its text changes, until the condition clears. On a database several daemons
share, the daemon that holds the issue, the project or the global claim keeps the notice, and
a daemon keeps those of the problems only it sees. Any other daemon refuses a dismissal and
names the one to send it to. The notices of a daemon that is gone for good last until a
daemon of that name starts again.

To follow the rows from `list watch`, start a summary connection. After the first
summary reply, send the second request on the same connection. These examples
include the socket request envelope.

```jsonl
{"by":null,"command":{"command":"watch_summary"}}
{"by":null,"command":{"command":"follow","what":{"list":"watch"}}}
```

The first list reply contains one `put` per open issue, pending creation and open
milestone. An empty list has `"changes":[]`. Here the list has one issue. The next
two replies show its title edit while pending and after confirmation.

```jsonl
{"reply":"changed","version":0,"changes":[{"put":{"list":{"project":"watch","id":{"issue":12},"row":{"issue":{"number":12,"title":"Lamp","milestone":null,"labels":[],"state":"open","stage":null,"stage_version":null,"updated_at":null,"version":"v1-d3a6ca4c69f763d2b4cf2befa14d871053d3b53c4393fb40cf05fee442431d8d","pending":[]}}}}}]}
{"reply":"changed","version":1,"changes":[{"put":{"list":{"project":"watch","id":{"issue":12},"row":{"issue":{"number":12,"title":"Lamp oil","milestone":null,"labels":[],"state":"open","stage":null,"stage_version":null,"updated_at":null,"version":"v1-108e3bcfdc62845b3790433970a76b80cf2302d51220d9a32bc7931083711dd8","pending":["vimes"]}}}}}]}
{"reply":"changed","version":2,"changes":[{"put":{"list":{"project":"watch","id":{"issue":12},"row":{"issue":{"number":12,"title":"Lamp oil","milestone":null,"labels":[],"state":"open","stage":null,"stage_version":null,"updated_at":null,"version":"v1-1421418aa4461732bba9fbca5e40ffa1df96fc8c256d451fa1adbc60e393b1f1","pending":[]}}}}}]}
```

Apply the replies in arrival order. Use the row's `version` for guarded edits.
The outer version belongs to the stream that sent the change. A row's key
combines the configured project with `{"issue":12}`, `{"milestone":12}` or
`{"creating":"vimes"}` for a pending creation. When the tracker assigns a number,
one reply removes the temporary key and puts the numbered row.

A repeat follow acknowledges the request with no additional rows. To drop the
list, send the request below. Its reply removes the rows this connection held.
Project and issue subscriptions continue.

```jsonl
{"by":null,"command":{"command":"unfollow","what":{"list":"watch"}}}
{"reply":"changed","version":0,"changes":[{"gone":{"list":["watch",{"issue":12}]}}]}
```

A daemon without a complete local list refuses the follow. For example, a
daemon still waiting for its first issue sync can reply

```jsonl
{"reply":"refused","why":"no complete open issue listing for ankh-morpork/watch"}
```

If the listing becomes unavailable or the connection falls behind, the daemon
closes the stream. Reconnect and send both opening requests again.

`temet-work mcp [--allow read|act]` serves the same views and commands as MCP tools over
standard input and output, for an agent's MCP client. At `read`, the default, it offers
`status`, `issue`, `closed`, `screen`, `settings`, `timeline`, `thread`, `decisions`, `questions`, `notes`,
`scores`, `experiments`, `offerings`, `steps`, `text`, `runs`, `change`, `docs`, `sessions`, `show`, `search`,
`code` and `ci`, each answering with its
command's text; `act` adds `note`, `tell`, `ask`, `answer`, `plan`, `ready`, `review`, `rule`, `choose`,
`overturn`, `proposal`, `hold`, `resume`, `pause`, `move`, `refine`, `depend`, `stop`, `start`,
`assign`, `unassign`, `file`, `investigated`, `set` and `unset`. A tool above the server's
level is not listed, and calling it is refused.

At `read` each request says it is from a read-only run (`"read_only": true`), and the daemon
holds it to that: it refuses a command that changes something, and a read that needs a call
the runner's extension lists in its `acts` (`docs/extensions.md`, "Manifests and grants").
`screen` needs `runner.screen`. `project_of`, `docs`, `sessions`, `show` with `on` and the
session of a step need `runner.exec`, which runs a program. A discussion session is held the
same way. Other requests are not.

For example, call `code` with `{"project":"watch","query":"src/bell.rs:14","callers":true}`
to list calls to the function at that line. Omit `callers` to read the function.
Add `"at":"1a2b3c4d"` to read a particular commit.

`temet-work parts` prints the version and the parts compiled in, without asking the
daemon.

`temet-work --version` prints one line, `temet-work <version> (<build id>)`, without
asking the daemon. The build id is the commit the binary was built from, as
`temet-workd --version` shows it.

A command an agent runs is recorded as that agent's (see "How the daemon knows who sent a
command"). A ruling and a choice recorded with `choose` are each a decision, listed by
`temet-work status` with its numbered options, the option taken, who decided and why, then
its cost to undo and its point: the issue's merge, after which overturning it costs more,
as in `cost medium, point merge`, and `point merge (passed)` once the issue is
done. A choice costs what its agent gave. An approval costs high, since the
loop does not take back a merged change, and a send-back costs low, since the author's fix
finishes either way and the issue merges once the checks pass. `status --json` gives the
cost as `low`, `medium` or `high`, and the point as `merge` with whether the issue is past
it. It gives the point no time, since nothing in temet-work knows when a merge will
happen. Only a ruling recorded before rulings kept them has neither, and `status` prints
none for it.

## Finding the project of a folder

`temet-work project-of pseudopolis /srv/ankh-morpork/watch` prints a project id
or `none`. The MCP tool `project_of` takes `machine` and `path`. Both use the
deepest configured checkout or active work folder containing the path on that
machine. The folder can be offline.

For other paths, the daemon asks the machine once for the folder's Git origin.
It compares the host and repository path with the active projects' clone
addresses. It returns `none` for a folder outside Git, a missing origin or an
unknown repository. It refuses a failed probe or a match to multiple projects.

## Reading code and CI

### Project documents and session history

These reads require a person token, including at the MCP `read` level. The CLI
can read the person's token file. The MCP server takes the token only from
`TEMET_WORK_PERSON_TOKEN` in its environment. The daemon refuses an agent
or a missing or invalid token before contacting a source.

| CLI | MCP tool | Arguments |
| --- | --- | --- |
| `temet-work docs watch` | `docs` | `{"project":"watch"}` |
| `temet-work show watch CLAUDE.md --on ankh` | `show` | `{"project":"watch","path":"CLAUDE.md","on":"ankh"}` |
| `temet-work sessions watch` | `sessions` | `{"project":"watch"}` |

On the socket add `"command"` with the tool name to those arguments.
Both lists return JSON with the project id in `project` and an `errors`
array. Check it even when the read succeeds. It names failed sources,
timeouts and incomplete lists. A successful source can return an empty list.
If all sources fail, the daemon refuses the request.

`docs` returns `documents` in path order. A row with `"machine":null` comes
from the default head in the shared bare copy. This includes a root README,
root Markdown files such as AGENTS.md and CLAUDE.md, and regular files
anywhere under `docs/`. Read its `path` with ordinary `show`.

A row with a machine name comes from that machine's main or parent checkout,
falling back to a listed standalone clone. A missing checkout adds nothing.
The same path can appear in both sources. Pass the row's `machine` as `on`
to read the local text. This excludes `at`. Git must still ignore the path
and leave it untracked. Only CLAUDE.md, CLAUDE.local.md and files under
`.claude/rules/` qualify. Each must be a regular UTF-8 file of at most
128 KiB without NUL bytes. Symlinks and paths that leave the checkout are
refused. The helper examines up to 256 candidate paths per machine.

`sessions` returns a `sessions` array, newest activity first. A session can
belong to a person or a daemon agent. Its recorded folder must be a project
checkout, listed folder, issue or readers' worktree, registered Git worktree,
or a descendant. Each row has `machine`, `runtime`, `session_id`, `folder`,
`first_prompt`, `pull_requests` (distinct explicit links), `cost_cents`
(null when unknown) and `last_active_ms` (Unix milliseconds, falling back to
the file's modification time). The helper skips malformed records and
subagents. It reads recent files first, up to 32 MiB per transcript and
256 MiB per runtime, and returns up to 16 KiB of the first prompt.

Each request runs off the daemon loop. The repository snapshot has 20 seconds.
The runner makes at most one call per eligible machine, up to four at a time,
with 20 seconds per call and 30 seconds across machines. It skips machines
that exclude the project. These reads take no session or command slot.

### Choosing models and agent files

`temet-work offers watch` and the read-only MCP tool `offers` with `{"project":"watch"}`
send `{"command":"offers","project":"watch"}`. The daemon replies with one JSON object.

| Field | Meaning |
| --- | --- |
| `project` | The requested project id. |
| `commit` | The full commit id at the head of its default branch. |
| `runtimes` | Each runtime available in this build, including task overrides, with `runtime`, `models` and `efforts`. |
| `referenced_agent_files` | Repository paths the stages name, including files that are missing. |
| `agent_files` | Regular `.md` files directly in the agents folder, including files no stage names. |

A model entry can be a name or a pattern. An empty `models` list accepts any model.
An empty `efforts` list means the runtime takes no effort setting. The catalog describes
the build. It does not check installed programs or signed-in accounts.

The daemon fetches the default head once through the project's shared copy. It uses
that commit for `.temet/flow.toml` and for the agents folder named by `[project].agents`.
With no flow file the folder is `.claude/agents` and the reference list is empty. A missing
folder gives an empty file list. A file can occur in both lists. An analyst sees only
permitted paths. If the flow itself is hidden, both lists are empty. Invalid flow files
and failed Git reads return a refusal.

### Reading code and checks

`change`, `show` without `--on`, `search`, `code` and `ci` give anyone, a person, any agent or the window, the
context of an issue without a checkout or a build: each is one request on the daemon's
socket, and it changes nothing. As JSON, with an issue written
`{"project":"watch","key":"12"}`:

```json
{"command":"change","issue":{"project":"watch","key":"12"},"by_commit":true}
{"command":"show","project":"watch","path":"src/rota.rs","at":{"issue":{"project":"watch","key":"12"}}}
{"command":"search","project":"watch","pattern":"fn rota","at":{"commit":"1a2b3c4d"}}
{"command":"code","project":"watch","query":"ring","callers":true,"at":"1a2b3c4d"}
{"command":"search","project":"watch","words":"LAMP oil"}
{"command":"ci","issue":{"project":"watch","key":"12"}}
```

`project` on `change` and `at` on `show`, code `search` and `code` may be left out. A refusal says why, and
the command line exits 1 on it.

- `change ISSUE [PROJECT]` prints each open pull request of the issue, in the order its
  repositories merge, as the diff from where its branch left the default branch to its
  head. Each starts with a line naming its project, repository, number, how many commits
  it has, and the two commits. For an issue that changes several repositories, PROJECT
  picks one. `--by-commit` prints each commit in order instead, with its id, its message
  and its diff. An issue with no open pull request on record, or none in PROJECT, is
  refused, and the refusal names the repositories that have one.
- `show PROJECT PATH` prints the file at PATH as it is at the head of the repository's
  default branch. `--at ISSUE` reads it at the head of that issue's pull request in the
  project, and `--at COMMIT` at a commit, by its hexadecimal id or at least its first 4
  characters. A folder, or an empty PATH for the top folder, lists its entries, one per
  line, with a slash after each folder. A binary file is named with its size. A path,
  commit, pull request or project the repository does not have is refused with the
  reason.
- `search PROJECT PATTERN` prints each line of the repository's files at the same points
  that matches PATTERN, an extended regular expression as `grep -E` takes it, as
  `path:line:text`. It prints at most 1,000 lines, then a line counting the rest. When
  nothing matches it says so. The words after PROJECT make the pattern.
- `code PROJECT NAME|FILE:LINE [--callers] [--at COMMIT]` prints a whole Rust or
  JavaScript function with its path, inclusive line range, name and commit. It reads
  the default branch's current head unless you give a hexadecimal commit id of at
  least four characters. If several definitions share a name, the reply lists their
  locations. Give a qualified name such as `Watch::report` or `Bell.report`, or use
  `src/bell.rs:14` to select the innermost function on that line. Lines start at one.
  With `--callers`, either selector lists calls by path, line, byte column and enclosing
  function. Calls match the final name across types and files. Passing a function as
  a value does not count. If there are no visible calls, the reply says so.
  The daemon indexes `.rs`, `.js` and `.mjs` files on demand. If any of those files
  exceeds 8 MiB, the read fails.
- `temet-work search watch LAMP oil --issues` finds open issues whose title and body
  together contain both `lamp` and `oil`. Each whitespace-separated word is a literal
  substring, ignoring case. A match in either field counts. The daemon returns the
  matching issue numbers once each, for example `{"numbers":[12]}` in the text of a
  `Done` reply. Only numeric issue keys appear. An analyst's results omit holdout cases.
  Use `words` alone for this search. Blank input and combinations with `pattern` or `at`
  are refused. The MCP `search` tool takes a code pattern.
  A failed sync leaves the last good listing available. Before the first successful
  sync the daemon gives the reason it cannot answer. A closed issue retained while a
  merge finishes is absent from results.
- `ci ISSUE` prints each of the issue's pull requests with each of its checks and the
  check's state: `passed`, `failed`, `running`, `waiting`, `skipped` or `cancelled`.
  After them comes the output of each failing check's failed steps, whole: on GitHub the
  lines of the Actions job's log written while its failed steps ran, by the steps' start
  and end times, on GitLab the failed job's log. A failing
  check the code host keeps no log of, such as one an outside app reports, prints its
  summary and web address instead.

`change`, `show` without `--on`, code `search` and `code` read the code-host part's one copy of the repository,
kept beside the event log (`docs/privacy.md`), so readers of one repository share it and
none makes a checkout. A read at a head fetches that head first, so it shows a commit
pushed just before it. A read at a commit the copy already holds fetches nothing. These
reads run on a thread of the daemon's pool, so the daemon answers other requests while
one fetches. `ci` answers from the checks the daemon's own read of a pull request in
review found, while the project's webhook channel is connected and they still hold: until a
delivery names the pull request, a read finds another head commit, or the channel drops.
With no channel connected, the checks held may be a `ci_every` old, so it asks the code host, with the ETags of the answers the daemon
already holds, so checks unchanged since its own last read cost GitHub's rate limit
nothing. Asks for one pull request at the same moment share one call, and on GitHub the
output of a failed job's steps is read once and kept while the daemon runs, so a `ci`
answered from held checks whose logs are kept asks GitHub nothing.

The same copy gives each project its own file, `.temet-work/config.toml`, read at the head
of its default branch with the brief files it names: when the daemon starts, every
`sync_every` while the project's webhook channel is not connected or the last read failed,
at once when the channel delivers a push to the default branch, and once after the channel
connects again. A read whose head is the commit read before fetches that head and reads
nothing more. A pull request that changes the file has no effect until it merges, and an
author's `ready` for one is refused (above).

## Versions and command progress

Send the version read in the command's `expect` field. For a repository write, put the
field beside `id` and `write`. Copy the JSON value as returned by the read.

| Change | Version to send in `expect` |
|---|---|
| `set`, `unset` | `version` for the exact setting scope, role and key, including keys with no local value. The settings text lists local versions for its displayed keys. A followed issue's `choices[].set[KEY].version` gives the local version of a stage-role setting. A plain `model` version is bound to the runtime that role runs. |
| `move` | The issue’s `stage_version` in `list`, or its `version` in `view`, `issue` or a followed issue line or detail. |
| `run_milestone`, `pause_milestone`, `resume_milestone`, `stop_milestone`, `cancel_milestone_at` | The milestone's `run.version` in `view` or the project summary. Setting a time, taking it back and running its scheduled action each advances it. |
| `schedule` with the verb `switch` | The schedule's `version` in the project's `schedules` in `view` or the project summary. |
| `warm` | The stage's `version` in the project's `warm` list in `view` or the project summary, `0` before its first warm session. |
| `set_workflow`, `plan_stages`, each member of `apply_workflow` | The workflow's `at_ms`, or `0` when the read found none. |
| `write` of kind `labels`, `move`, `issue_edit` | The matching issue's `version` in `list` or `repo`. |
| `write` of kind `milestone_edit` | The milestone's `version` in `list` or `repo`. |
| `write` of kind `label` with action `rename`, `recolour` or `delete` | The label's `version` in the `repo` answer, matched by numeric id. |

A `version` request also reads the current version of a setting, issue, milestone run,
workflow, schedule or warm session. Its `target.kind` is `setting`, `issue`, `milestone`,
`workflow`, `schedule` or `warm`. For a
setting, name its `target` as in `set`, its `role` or null, and its `key`. The issue
and workflow targets take `issue`. The milestone target takes `project` and `milestone`, the schedule target
`project` and `name`, and the warm target `project` and `stage`.

```json
{"by":null,"command":{"command":"version","target":{"kind":"milestone","project":"watch","milestone":"Night Watch"}}}
{"reply":"version","version":4}
{"by":null,"client_id":"vimes-12","command":{"command":"pause_milestone","project":"watch","milestone":"Night Watch","expect":4}}
{"reply":"applied","text":"watch milestone Night Watch is paused, with 0 time(s) set","version":5}
```

The CLI and acting MCP fetch the version once before sending a guarded change. CLI
`--expect VERSION` and MCP `expect` send a supplied version as is. CLI `--force`
and socket `"force":true` mean last-write-wins. Force bypasses the version comparison
and the daemon still checks identity, authorization and the validity of the change.
Leaving out both `expect` and `force`, or supplying both, is refused.

A stale edit receives `{"reply":"refused","code":"changed","current":5,"why":"the record changed since it was read"}`.
Use the reply to show the conflict. The CLI and MCP send no replacement edit.
The guard compares the editable state the daemon most recently read from the repository.
A change made directly on the service can race an accepted write.

Both `watch` and `watch_summary` send a `progress` line for each admitted command
that changes data. The request's `client_id` correlates the lines. It accepts 1 to 100
letters, digits, dots, underscores or hyphens. The daemon assigns one when the client
omits it. Mirror writes use their existing `write.id`, including when the client asks
again for that write's status.

```json
{"reply":"progress","id":"vimes-12","state":"pending"}
{"reply":"progress","id":"vimes-12","state":"done"}
{"reply":"progress","id":"carrot-12","state":"pending"}
{"reply":"progress","id":"carrot-12","state":"refused","why":"the record changed since it was read","code":"changed","current":5}
```

Both watch forms receive the transitions in order across daemons on the same store,
independently of view updates. Pending is sent at admission. Done follows a successful
commit or the final result of work the command waits on, including a repository write.
Followers receive a safe refusal reason. The direct reply carries the full reason.
Progress is live and is not replayed when a follower reconnects.

## Repository changes

Use a configured project's ID to read its history in commit order.

```sh
temet-work changes watch
temet-work changes watch --after d-1 --kind labelled
temet-work emit watch opened number=12
temet-work emit watch labelled number=12 label=night
```

Each page has up to 100 `changes`. Pass `next` as `--after` while it has a value.
The cursor is exclusive and belongs to that project. The daemon locates the cursor
before filtering by kind, so you can change filters between pages. An unknown ID
or a daemon without a store gives a refusal.

A project followed on a `watch_summary` connection receives each new committed
change in a `repository_change` reply. Its `change` has the same fields and ID as
the history entry. To catch up after a disconnect, follow the project again, buffer
live replies and read history after the last ID you processed. Discard duplicates
by project and ID. A slow connection can close if it falls behind.

```json
{"reply":"repository_change","change":{"project":"watch","id":"d-1","at_ms":1781542800000,"source":"channel","kind":"labelled","number":"12","label":"night"}}
```

Only a person can use `emit`. It records a change with source `person` in the
project's history and sends it to followers. It makes no upstream edit.
Use the following fields with `emit`. The `number` is a string and can be an
issue key. The daemon sets `at_ms` in milliseconds since the Unix epoch.

| Kind | Fields |
| --- | --- |
| `opened`, `closed`, `reopened` | `number`, optional `milestone` |
| `labelled` | `number`, `label`, optional `milestone` |
| `pull_opened`, `pull_closed` | `number` |
| `merged` | `number`, optional `branch` it merged from |
| `check_passed`, `check_failed` | `branch`, `head`, `name`, `run` |
| `push` | `branch`, `before`, `after` |

Use branch names without `refs/heads/` and full commit IDs. For a delivered
GitHub branch push with two usable endpoints, the daemon requests one comparison
unless it already knows the move. For a new branch, `before` is all zeroes and
the commit IDs come from the delivery. A failed comparison appears in Problems
and leaves both endpoints on the change. The `commits` list
holds up to 100 IDs and `complete` says whether it covers the range.

The first committed ID stays valid. A delivery seen first uses its ID and source
`channel`. A change seen first on a read keeps its generated ID and source `read`
when a matching delivery arrives. The initial read supplies a silent baseline.
A matching delivery can still publish that change once. For pushes the daemon
matches the branch and both commit IDs, even after the branch advances.
Later reads use the regular tracker sync for issues, review reads for pulls and
checks, and the shared Git copy for default-branch moves. Only terminal check
runs with a known branch can report a pass or failure. A label removal updates
membership silently, so adding it again produces a new change. GitHub can
report every kind. GitLab covers issues and pulls, and Jira covers issues. An adapter reports unsupported kinds as `not offered`.
Without a channel, a branch outside those reads or an issue opened and closed
between syncs can go unseen.

## Open issues and milestones

`temet-work list PROJECT` prints one JSON object. Use the configured project id, even
when the tracker and code host have different names. For example, `temet-work list watch`
sends this request. The second line is the socket reply for a project with no open rows.

```json
{"by":null,"command":{"command":"list","project":"watch"}}
{"reply":"done","text":"{\"milestones\":[],\"issues\":[]}"}
```

The CLI prints the contents of `text`. Each array contains only open rows.

| Array | Fields |
|---|---|
| `milestones` | `number`, `title`, `due_on`, `state`, `updated_at`, `version`, `pending` |
| `issues` | `number`, `title`, `milestone` (number or null), `labels` (each with `name` and `color`, empty colour if unknown), `state`, `stage`, `stage_version`, `updated_at`, `version`, `pending` |

`updated_at` is the tracker time, or null if unknown. Use `version` for repository
edits. Use `stage_version` for a flow move. The stage and its version are null until
the daemon knows that issue by project and key. A move between stages appears when
applied. Editing a label definition still takes the label id and version from `repo`.

`pending` lists the client ids of accepted writes affecting the row in acceptance
order. A new issue has a null number and version until the tracker assigns its
number. On success the id disappears immediately. The daemon shows the confirmed
fields while its listing lags, until each field catches up or ten minutes pass.
A refused or failed edit drops out independently. Edits to bodies or descriptions
alone do not appear here. The hour of completed writes in `repo.pending` applies
only to that reply.

The receiving daemon reads its last complete local listing once, even if another
daemon sends the writes. It never requests a sync. An unknown project, a project
using only an area tracker, a build or service without listing support, or missing
local data gives a refusal with the reason. A stale lookup that finishes after a
newer listing can also be refused.

## Labels and a milestone on an issue

```sh
temet-work tracker watch#12
temet-work label watch#12 "area: lamps" --expect v1-3f9c
temet-work assign-milestone watch#12 3 --expect v1-8b20
```

`tracker` prints JSON with the issue's `labels`, `milestone` and `version`, its
writes not confirmed yet in `pending`, and in `can_take` the labels its
repository has and its open milestones. `label` adds labels and keeps the ones
the issue has. `assign-milestone` puts an issue that has no milestone in an
open one, by number. Neither moves the issue to another workflow stage, which
is what `move` does.

Each command reads the repository once and sends at most one write. It then
asks after that write once a second, for up to 30 seconds. `--expect` takes
the `version` from `tracker`. Without it the command uses the version it just
read. They are a person's commands, and those of a scheduled session whose
schedule allows them. The MCP tools are `tracker`, `label` and
`assign_milestone`.

Nothing is sent when the issue has the labels or that milestone already. These
are refused:

- `changed (current version ...)`: the issue changed since the version given;
- `... has no label area: dragons`: a new label is not made;
- `... has no open milestone 9`;
- `watch#12 is in milestone 3 and stays there`;
- `... is not an open issue of its repository`;
- `write ... is not confirmed yet`: it was sent, and `tracker` lists it until
  the tracker confirms it.

They work where the mirror part serves the project's tracker, which today is
GitHub.

## Repositories for other clients

The mirror part (`crates/parts/mirror`) serves GitHub repositories to clients such as
TemeT on herdr. The daemon shares repository reads across clients and makes each write
once. `repo`, `pull` and `write` accept a repository even when no project names it.
`repo` and `write` also take a configured project's id for the repository of its tracker.
`pulls` takes a configured project id.

```json
{"by":null,"command":{"command":"repo","repo":"ankh-morpork/watch"}}
{"by":null,"command":{"command":"pulls","project":"watch"}}
{"by":null,"command":{"command":"pull","repo":"ankh-morpork/watch","number":12,"sha":"c0ffee1"}}
{"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-1796201000000-4211","write":{"kind":"issue","title":"The Watch needs a new kettle","body":"","labels":["area: watch"],"milestone":3}}}
```

These examples use a project with a custom flow that omits both issue format settings.
A person can file directly or use a client id for a GitHub creation. After the
milestone write finishes, an issue can name that milestone.

```json
{"by":null,"command":{"command":"file","project":"watch","title":"Polish the boots","labels":["parade"]}}
{"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"watch-parade","write":{"kind":"milestone","title":"Parade","description":"Night Watch","due":"2028-02-29"}}}
{"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"watch-lamps","write":{"kind":"issue","title":"Light the lamps","body":"Before dusk","milestone_name":"Parade","labels":["patrol"]}}}
```

- `repo` answers `{"reply":"repo","state":{...}}`. The state is what TemeT's cache file
  holds (`~/.cache/temet/github/OWNER/NAME.json`), with a `version` on each editable object: `milestones`,
  `issues` (each with `depends`, `related` and `linked_branches`), `closed` (every issue
  closed since the start of the day a week ago), `pulls` and `labels`. Every open pull
  request in `pulls` has `merge_state`, `checks` and `failed_checks`, and, from GitHub's
  answer for that one pull request, `additions`, `deletions`, `changed_files`, `commits`,
  `comments`, `review_comments` and `mergeable_state` as GitHub gives it (`clean`,
  `behind`, `dirty`, `unstable`, `blocked`, `draft`, and `unknown` while GitHub works it
  out); each of the seven is `null` when that answer could not be read. A closed or merged
  pull request has none of them. Beside them the state has `repo`, `url`,
  `default_branch`, `branches` (each branch's head), `checks` (the check runs of each open
  pull request's head and of the default branch's head, by commit, each run with `id`,
  `name`, `status`, `conclusion`, `started_at`, `completed_at` and `html_url`),
  `read_at_ms` (when the daemon last read GitHub for it), `following` (whether its webhook
  channel is connected) and `pending`.
- `temet-work pulls PROJECT` prints a JSON array. On the socket the array is the
  `text` string of a `{"reply":"done","text":"..."}` reply. For example, when
  `watch` uses `ankh-morpork/watch` on GitHub for both code and issues,
  `temet-work pulls watch` might print

  ```json
  [{"number":12,"title":"Mend the boots","state":"open","sha":"c0ffee1","branch":"misc","draft":true,"checks":"running","issue_key":{"service":"github","source":"ankh-morpork/watch","key":"1"},"issue":{"number":1,"title":"Sam Vimes's boots let the rain in","milestone":1,"labels":[{"name":"area: boots","color":"#d94fb0"}],"state":"open","updated_at":"2026-12-11T00:00:00Z","closed_at":null}}]
  ```

  Every open pull is included, even a draft or one without a linked issue. A merged
  pull stays through seven rolling days after `merged_at`, a closed unmerged one
  through seven days after `closed_at`. The cutoff is inclusive and checked at each
  read, including cache hits. A missing or invalid closure time excludes that pull.
  `sha` is the head commit. `checks` is `passed`, `running`, `failed` or `unknown`.
  The fields above are the whole row. An empty list is `[]`.

  The receiving daemon asks the project's code host for one collection, sharing
  the refresh and cache with `repo`. It reads a page only on `pull`. There is no
  background list read or automatic retry. An unknown project, missing mirror part,
  unavailable code host or failed read returns a refusal with the reason.
- `pull` answers `{"reply":"pull","pull":{...}}`, one pull request at the head commit
  `sha` (7 to 64 hex digits, the whole commit or its start): `repo`, `number`, `sha` (the
  whole commit), `state`, `base`, `title`, `url`, `draft`, `branch`, `author`,
  `created_at`, `merged_at`, `closed_at`, `body`, `mergeable_state`, `checks` (every
  check run of the head, with `id`, `name`, `status`, `conclusion`, `started_at`,
  `completed_at` and `html_url`), `read_at_ms`, `changed_files`, `files` (each with
  `filename`, `status`, `additions`, `deletions`, `changes`, `previous_filename` and
  `patch`, `null` for a binary or a large file; at most 2,000 files, so a list shorter than
  `changed_files` stopped there), `commits` (`sha`, `message`, `author`, `date`), `reviews`
  (`id`, `author`, `state`, `body`, `submitted_at`, `commit_id`, `url`),
  `review_comments` (the comments on its lines, with `path`, `line`, `side` and
  `in_reply_to`), `comments` (its conversation), `compare` (`ahead_by` and `behind_by`
  its base branch, and `status`), `failed`: each failed check run with `id`, `name`,
  `conclusion`, `url`, `job` (its Actions job, when it is one), `lines` (the last 40 lines
  its job's failed steps wrote up to the last line that says something failed, passing
  over the runner's own `Process completed with exit code N`; without their times or
  colours, blank lines and the lines of tests that passed or ran slow) and `why` (why it
  has no lines: not an Actions job, or the log could not be read), `issue_key` and
  `issue`. `issue_key` is `null` or `{"service","source","key"}`, identifying the linked
  issue by its tracker service, repository or tracker project, and key. `issue` is `null`
  or the compact issue row (`number`, `title`, `milestone`, `labels` with `name` and
  `color`, `state`, `updated_at` and `closed_at`). The daemon resolves the link from an
  explicit workflow association matching the code host, repository and pull number first
  (keeping the issue's actual tracker source), then an `issue-N` branch name, closing
  text in the description, and finally the same-repository linked-branch map for open
  pulls. Both commands resolve inferred links against the project's issue tracker,
  which can differ from its code host. To open a row, send its `number` and `sha`
  with the project's `repo` and optionally its `project` id, for example
  `{"command":"pull","project":"watch","repo":"ankh-morpork/watch","number":12,"sha":"c0ffee1"}`.
  A supplied project must own the requested repository and selects its code host.
  Without `project`, `pull` uses the tracker common to projects matching the code
  host and repository, falling back to the repository itself when there is no
  match or the trackers differ. An unlinked pull returns `null` for both
  fields. A linked issue missing from local data and the on-demand lookup, or held by an
  unsupported tracker service, keeps `issue_key` and returns `issue: null`. A failed
  issue or linked-branch lookup returns the service error reason to the caller. An ask
  for a head the pull request is no longer at is refused, naming the head it is at.

  ```json
  {"reply":"pull","pull":{"repo":"ankh-morpork/watch","number":12,"sha":"c0ffee1","state":"open","branch":"misc","files":[],"commits":[],"reviews":[],"review_comments":[],"comments":[],"compare":{"ahead_by":1,"behind_by":0,"status":"ahead"},"failed":[],"issue_key":{"service":"github","source":"ankh-morpork/watch","key":"1"},"issue":{"number":1,"title":"Sam Vimes's boots let the rain in","milestone":1,"labels":[{"name":"area: boots","color":"#d94fb0"}],"state":"open","updated_at":"2026-12-11T00:00:00Z","closed_at":null}}}
  ```
- The daemon reads a page once for each head. A second ask for the same head is answered
  from memory with nothing sent, unless a `repo` read since the page's check runs were read
  saw them change: then only the check runs and the job and log of each newly failed run
  are read again. `issue_key` and `issue` are attached outside the per-head cache on each
  request, so changes to the workflow association or the linked issue appear without
  re-reading the pull page or refreshing the whole repository. When an open pull page
  needs the same-repository linked-branch fallback and no fresh branch map is held, it
  reads linked branches alone without forcing a repository refresh. Missing GitHub issues
  are fetched by key through read-only GraphQL in batches of up to 100 distinct keys and
  reused while fresh (60 s, or 10 min on a quiet connected webhook channel, invalidated
  on delivery, reconnect or write). At most 64 open pull pages and 64 MB are kept in memory
  (oldest dropped first, none for closed or merged pulls), and a page is dropped when a
  `repo` read finds it closed or at another head.
- The daemon reads the repository again only when what it holds can have changed: after a
  minute, or, while the webhook channel a project's `webhook_channel` names for it is
  connected, when a delivery or a reconnect came, or ten minutes passed. Every read goes
  with its ETag. A write it made — or a recent durable `WriteDone` outcome observed from the
  shared database by a follower daemon — marks the repository to be read again once, and
  what GitHub's answer to the write confirmed is laid over every state given after it: a new
  issue in `issues`, labels or a milestone on their issue, a merged pull request as `merged`,
  a created, renamed, recoloured or deleted repository label in `labels` and in issue label
  references (without disturbing a different label id that later reuses a deleted name), an
  edited milestone's confirmed fields kept in normal milestone sort order, and an edited open
  or recently closed issue's confirmed title, body, body-derived `related` links and
  `updated_at`. Superseded fields and label names are coalesced by identity so earlier writes
  cannot resurrect older names or colours. GitHub's lists can answer from a cache for about a
  minute after a write, so each overlay stays until the lists show it, for at most ten
  minutes. Subsequent warm reads within the cache window make no GitHub calls. An image write
  appears in `pending`, and the next repository read picks up its branch in `branches`.
- `write` answers at once, before anything is sent: `{"reply":"write","id":ID,"state":"pending"}`.
  The write is logged as `WriteAsked` first, so a restart or global-claim takeover carries it
  on. Its `kind` is one of:
  - `issue` takes a non-blank `title`, optional `body`, `labels` and either a milestone
    number in `milestone` or a non-blank `milestone_name`. A missing name fails the write.
    The daemon checks the same issue format as `file`. Outside clients supply any
    required session line in `body`. For example, a project requiring headings
    `Why` and `Check` can receive this write.

    ```json
    {"command":"write","repo":"ankh-morpork/watch","id":"watch-grate","write":{"kind":"issue","title":"Replace the kettle","body":"Filed by session watch-12.\n## Why\nThe kettle leaks.\n## Check\nBoil water.","depends_on":[7],"workflow":{"until":"plan-review"}}}
    ```

    `depends_on` lists positive issue numbers in this repository. The daemon links
    distinct blockers in order. A workflow needs exactly one active project tracking
    the repository on the selected service. A repository with no project can still
    receive an issue with blockers. `workflow` takes `runs` (default true), `until`
    and the same optional `stages` list as `set_workflow`. An empty blocker list
    works for a workflow alone.

    The issue can appear on the tracker while the write is pending. The daemon saves
    its number and URL before linking, verifies uncertain links before retrying and
    keeps each result. A refused blocker leaves the issue in place. The daemon still
    tries the other links and initializes the workflow unless a workflow was already
    saved. After the issue holder saves it or reports an error, the same write ID
    returns `done` or `failed`. A failure after creation includes `issue`, `url`
    and `why` with each failed blocker and its error. The repository's `pending`
    entry includes the receipt, confirmed `linked` numbers and any `error`.
    Resend the identical request to read progress, even after a format change.
  - `milestone` takes a non-blank `title`, optional `description` and optional calendar date
    `due` in `YYYY-MM-DD`. The result carries `milestone` (number) and `url`. When an answer
    is lost, the daemon checks for the title before sending again.
  - `labels`: `issue` and `labels` (the whole label set it goes to).
  - `move`: `issue` and `milestone` (`null` to take it out of its milestone).
  - `merge`: `pull`, `method` (`squash`, the default, `merge` or `rebase`), and `sha` (the
    head the client saw, so a push after it merges nothing).
  - `label`: repository label management, with explicit `action`:
    - `make`: `name` (non-blank) and `color` (six hex digits with an optional leading `#`;
      six hex digits are sent to GitHub).
    - `rename`: current `name` (non-blank), positive numeric `label_id` (from `repo.labels`)
      and `new_name` (non-blank).
    - `recolour`: current `name` (non-blank), positive numeric `label_id` and `color` (six
      hex digits with an optional `#`).
    - `delete`: current `name` (non-blank) and positive numeric `label_id`. Uses GitHub's
      repository-label deletion semantics, including when the label is attached to issues.
  - `milestone_edit`: positive `milestone` number and at least one of `title` (non-blank when
    supplied), `description` (empty string clears it) or `due_on` (ISO calendar date
    `YYYY-MM-DD`, sent to GitHub as `YYYY-MM-DDT00:00:00Z`). Omitted fields stay as they are;
    omitting `due_on` keeps the current due date.
  - `issue_edit`: positive `issue` number and at least one of `title` (non-blank when
    supplied) or `body` (empty string clears it). Omitted fields stay as they are. The daemon
    checks that the target is an issue before patching and refuses pull request numbers.
  - `image`: `content` (canonical standard padded base64 encoding 1 byte to 10 MiB decoded,
    at most 13,981,016 base64 characters), `extension` (`png`, `jpg`, `jpeg`, `gif` or
    `webp`, case-insensitive; `jpeg` is stored as `.jpg`) and optional `alt` text (defaults
    to `"image"` when omitted or blank; escaped for Markdown). Uploads to the repository's
    configured `[mirror] image_branch` setting (`temet-images` by default), snapshotted on
    the accepted write record so setting changes or claim takeovers keep the original branch.
    Conflicting `image_branch` overrides across active projects targeting the same repository
    are refused before `WriteAsked`.

  Examples of the new `write` requests and their terminal `done` replies:

  ```json
  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-1","write":{"kind":"label","action":"make","name":"area: boots","color":"#d94fb0"}}}
  {"reply":"write","id":"omit-1","state":"done","kind":"label","action":"make","label_id":7,"name":"area: boots","color":"#d94fb0"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-2","expect":"v1-label-version","write":{"kind":"label","action":"rename","name":"area: boots","label_id":7,"new_name":"area: soles"}}}
  {"reply":"write","id":"omit-2","state":"done","kind":"label","action":"rename","label_id":7,"name":"area: soles","previous_name":"area: boots","color":"#d94fb0"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-3","expect":"v1-label-version","write":{"kind":"label","action":"recolour","name":"area: soles","label_id":7,"color":"123456"}}}
  {"reply":"write","id":"omit-3","state":"done","kind":"label","action":"recolour","label_id":7,"name":"area: soles","color":"#123456"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-4","expect":"v1-label-version","write":{"kind":"label","action":"delete","name":"area: soles","label_id":7}}}
  {"reply":"write","id":"omit-4","state":"done","kind":"label","action":"delete","label_id":7,"name":"area: soles"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-5","expect":"v1-milestone-version","write":{"kind":"milestone_edit","milestone":1,"title":"Night Watch","due_on":"2026-12-31"}}}
  {"reply":"write","id":"omit-5","state":"done","kind":"milestone_edit","milestone":1,"title":"Night Watch","due_on":"2026-12-31T00:00:00Z"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-6","expect":"v1-issue-version","write":{"kind":"issue_edit","issue":12,"title":"Dry boots","body":""}}}
  {"reply":"write","id":"omit-6","state":"done","kind":"issue_edit","issue":12,"title":"Dry boots","body":"","updated_at":"2026-12-12T10:00:00Z"}

  {"by":null,"command":{"command":"write","repo":"ankh-morpork/watch","id":"omit-7","write":{"kind":"image","content":"AQIDBA==","extension":"png","alt":"boot sole"}}}
  {"reply":"write","id":"omit-7","state":"done","kind":"image","branch":"temet-images","path":"images/<sha256>.png","url":"https://github.com/ankh-morpork/watch/blob/temet-images/images/<sha256>.png?raw=true","markdown":"![boot sole](https://github.com/ankh-morpork/watch/blob/temet-images/images/<sha256>.png?raw=true)"}
  ```

- Invalid writes (blank names or titles, missing required action fields, invalid colours,
  zero ids or numbers, no-op patches, invalid `due_on`, unsupported image extensions,
  malformed base64, empty or over-10-MiB images, or conflicting `image_branch` overrides) are
  refused before `WriteAsked` is recorded and before GitHub is contacted.
- `id` is 1 to 100 of `A-Za-z0-9._-`. The same id with the same write makes nothing, and
  the reply says where the first is: `pending`, `done` with what it made, or `failed` with
  `why` and `status`. The same id with another write is refused. An agent's `write` is
  refused: its issue's own commands change the tracker and the code host.
- Each write reaches GitHub once. After a timeout, a dropped connection, a 5xx or an image
  PUT 409 conflict, and for every write asked for before the daemon started or before a
  global-claim takeover, the daemon first looks for what the earlier try made before sending
  it again (at most three tries, waiting 10 s, then 20 s): an issue with the same title and
  body made by the token's user since the write was asked for; the pull request merged; a
  repository label confirmed by target lookup (checking `label_id` and requested name or
  colour, or bounded list lookup to confirm a deleted id is gone); a milestone or issue
  whose supplied fields already match; or an image at the deterministic create-only path
  `images/<sha256(id)>.<ext>` on the snapshotted branch, verified byte-for-byte with an
  uncached raw Contents read (an unexpected occupant fails the write). If the image branch is
  absent, the daemon creates an orphan branch whose first tree holds the image; if a
  competing request creates the ref first, it confirms the ref and falls back to the
  create-only Contents PUT. If a create-only PUT returns a missing-SHA 422 because the path is
  occupied, the daemon reads the same path on the accepted branch again. Matching bytes
  return the image Markdown. Different bytes fail the write and leave the existing file in
  place. A label set or a milestone move is the same change when made twice. A rate limit
  waits a minute. Other validation errors fail the write with GitHub's response.
- A write ends as a `WriteDone` event with what it made or `WriteFailed` with `why` and
  `status`:

  ```json
  {"seq":10143,"at_ms":1796201001410,"event":{"WriteDone":{"id":"omit-1796201000000-4211","repo":"ankh-morpork/watch","kind":"issue","issue":161,"url":"https://github.com/ankh-morpork/watch/issues/161"}}}
  ```

  A `labels` write carries `issue` and `labels`; `move` carries `issue` and `milestone`;
  `merge` carries `pull` and `sha`; `label` carries `action`, `label_id`, `name` and, when
  applicable, `previous_name` and `color`; `milestone_edit` carries `milestone` and the
  confirmed edited fields; `issue_edit` carries `issue`, the confirmed edited fields and
  `updated_at`; and `image` carries `branch`, `path`, `url` and `markdown` (never the
  base64 `content`). Note that `WriteAsked` holds the submitted write, including the encoded
  image bytes, in the durable event log (`docs/privacy.md`).
- `pending` in the state holds the repository's writes that are not finished and those
  that finished in the last hour: `id`, `kind`, `state`, `sent_ms`, `done_ms`, `error`,
  `issue` (for `issue`, its number once made, with `url`), and the write's own metadata
  fields (`action`, `label_id`, `name`, `previous_name`, `color`, `milestone`, `title`,
  `description`, `due_on`, `body`, `updated_at`, `branch`, `extension`, `alt`, `path`, `url`,
  `markdown`). Encoded image `content` is never returned in `write` replies, `repo.pending`,
  error messages or request log lines.

## Changing what the machine runs

```
temet-work project remove ID
temet-work project set ID authors=N|main path=PATH
temet-work group add ID projects=A,B does=refine,author agent=ID [milestones=M,N] [name=TEXT]
temet-work group remove ID
temet-work group set ID [projects=A,B] [milestones=M,N] [does=STAGES] [agent=ID] [name=TEXT]
temet-work agent add ID runtime=R model=M [effort=E]
temet-work agent remove ID
temet-work agent set ID [runtime=R] [model=M] [effort=E]
```

These are a person's: an agent's is refused, and the command line sends the person token as it
does for `hold`. `project add` is `temet-work add` (below). Each command changes the machine
file as a save of it would, through the daemon (`docs/configuration.md`, "Changing the machine
file while the daemon runs"): it is checked with what `temet-work check` says and what the
daemon checks of a save, applied, and written back to the file with its comments kept. A list
is comma-separated, and an empty one (`milestones=`) is none. `group set ID projects=watch`
takes every other project out of the group: what it was working there finishes and no new
agent starts on it. `project remove` takes the project out of every group and area and
removes its `[[milestone]]` tables, and the reply names them. `agent set ID effort=` takes the
effort away. An agent a group, or another agent's `escalate_to`, still names is refused for
removal, as is an id that does not exist or is taken, a stage that is not one, an `authors` that
is not a count of at least 1 or `main`, and anything the machine file would be refused for.
`[settings]`, machines, accounts, areas and variants have no command; they stay in the file.

On a database several daemons share, each daemon changes the machine file of its own machine,
so send these to the daemon on the machine they are for. Over MCP, with `--allow act`, the
tools `project`, `group` and `agent` take `verb` (`add`, `remove` or `set`), `id` and the same
keys. The desktop app's Manage view sends the same commands.

`temet-workd` takes `--database env:NAME|file:PATH` (or `TEMET_WORK_DATABASE`) to start without
a machine file, on a database that holds its projects, groups and agents; it writes the file.

## Choosing a database

Run these on the daemon's machine. They work before the daemon starts, with just the installed CLI.

| Command | What it does |
|---|---|
| `temet-work database start [--port 5432] [--name temet-work-pg]` | Uses Bash and OpenSSL with Docker or, if unavailable, Podman. Creates a pinned PostgreSQL 19 container on the loopback port with volume `NAME-data`, starts a stopped match or checks a running one. Conflicting settings leave the container alone. Saves the address after login if no selection exists. |
| `temet-work database use URL` | Connects to an existing PostgreSQL database and replaces the saved selection on success. A password in the URL can appear in shell history and process arguments. |
| `temet-work database status` | Reads the saved selection and prints the database, endpoint and whether it answers. Exits nonzero on failure. |

The selection is `$XDG_CONFIG_HOME/temet-work/database` (default `~/.config/temet-work/database`, mode 0600). Status checks that file even when a daemon uses an override. Run `temet-workd migrate` to apply migrations. The daemon reads its selection on startup. See [The database](configuration.md#the-database) for overrides and [Set it up](user-guide/setup.md) for the installation steps.

## Adding a project

`temet-work new` and `temet-work check` run on your machine and need no daemon.
`temet-work add` (also `temet-work project add`) sends the project to the running daemon when
it asks you nothing, that is when standard input is not a terminal and no `--config` names
another file, and writes the files itself as below when no daemon answers. `add` and `new` write the two files `docs/configuration.md` describes: the project
file in the repository, and the project's entry in the machine file. `check` reads them. A
running daemon applies the machine file when it is saved. Each of the three takes
`--config FILE` for a machine file other than this machine's.

### temet-work add

```
temet-work add [FOLDER|REPOSITORY] [--start] [--ask] [--path PATH] [--id ID]
    [--authors N|main] [--group GROUP] [--does STAGES] [--agent AGENT] [--runtime RUNTIME]
    [--model MODEL] [--effort EFFORT] [--no-group] [--create OWNER/NAME [--public]]
    [--print] [--config FILE]
```

`temet-work add` with nothing after it adds the project of the folder you are in. A folder inside
a checkout stands for the checkout, and a worktree for its main checkout. Your home folder is
refused. The project's automatic work begins paused: `temet-work start ID` starts it, and
`--start` starts it as it is added ("Pausing one project"). A repository or a checkout the
machine file has already is named with its project, and nothing is changed.

A folder with no GitHub repository is refused with what it lacks: a git repository, a commit, an
`origin`, or anything pushed there. `--create OWNER/NAME` makes what is missing, in that order,
creates the repository with `gh`, pushes the branch, and then adds the project. The repository is
private unless `--public` is given. Without `--create` nothing is made, committed or pushed, and
`--create` with `--print` says what it would do. Files git ignores stay out. When a file it would
push is named like a secret (`.env`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa` and the other
SSH keys, `.netrc`, `credentials.json`), it stops before it makes anything and names the file.
When a step fails, it says what was done, and the same command goes on from there.

The project is given as its checkout on this machine (`temet-work add /home/vimes/src/rota`)
or as its repository on the code host (`temet-work add github:ankh-morpork/rota`, or a clone
address). `add` reads from the checkout, at the head of the default branch after a fetch:

| What | Where it reads it | What it writes |
|---|---|---|
| The code host and the repository's name | the checkout's `origin` remote: `github` for a host whose name holds github, `gitlab` for one whose name holds gitlab | `repo` in the machine file |
| The tracker | the code host's own tracker | nothing: `[project] tracker` left out |
| Whether the project has CI | a `.yml` or `.yaml` file under `.github/workflows/`, or a `.gitlab-ci.yml` | `[checks] ci`, `true` or `false` |
| The setup command | the first lock file of the table below that the repository has | `[checkout] setup` |
| Whether the project file exists | `.temet-work/config.toml` at the head of the default branch | the pull request below, when it does not |

| Lock file | `setup` |
|---|---|
| `uv.lock` | `uv sync` |
| `poetry.lock` | `poetry install` |
| `pnpm-lock.yaml` | `pnpm install --frozen-lockfile` |
| `package-lock.json` | `npm ci` |
| `yarn.lock` | `yarn install --frozen-lockfile` |
| `Cargo.lock` | none: `cargo` fetches what it needs as it builds |

Given a repository whose checkout is not on this machine, `add` clones it to the path the
answers name, then reads it there.

What the repository and the flags do not answer takes a default. `--ask` asks for it instead, at
a terminal, in this order. Each question shows, as its help, the comment of the key its answer
goes in, and offers what the column before the last says:

| Flag | Question | The answer goes in | Offered by `--ask` | Default |
|---|---|---|---|---|
| `--path` | Where is its checkout on this machine? | `[[project]] path`; asked only when the project is given as a repository | none | none: `add` refuses a repository without it |
| `--authors` | How many authors work at once, or "main" for one in the checkout itself? | `[[project]] authors` | `1` | `1` |
| `--group` | Which group takes its issues: an existing group's id, or a new one's? | the `projects` of that `[[group]]`, or a new `[[group]]` | the machine file's first group | a new group with the project's id, which takes every milestone |
| `--does` | What stages does the new group run? | `[[group]] does`; for a new group only. The flag takes the stages in one value, separated by commas or spaces | `refine, author, review, arbitrate` | the same |
| `--agent` | Which agent do its roles run as: an existing agent's id, or a new one's? | `[[group]] agent`; for a new group only | the machine file's first agent | the same; with none listed, a new one named after its runtime |
| `--runtime` | Which runtime runs the new agent? | `[[agent]] runtime`; for a new agent only | `claude` | the first runtime signed in here that names a model, else `claude` |
| `--model` | Which model does it run? | `[[agent]] model`; for a new agent only | none | the first model the runtime names |
| `--effort` | How hard does it think? | `[[agent]] effort`; for a new agent whose runtime takes one, asked after the model. A runtime that takes none (gemini) is asked nothing, and its agent has no effort; `none` is refused for one that takes an effort | `high`, or the runtime's first effort when it takes no `high` | the same |

`--no-group` (`no_group` in the daemon's `add_project`) adds a project no group takes, for a
repository TemeT drives: the daemon reads it and keeps its notes, starts no agent on it, and
asks none of the group, stage, agent, runtime, model and effort questions, which it refuses
together with the flag.

`--id` gives the project's id. Left out, it is the last part of the repository's name, in
lower case, and `add` does not ask for it. A machine file that lists that id already is
refused, asking for another with `--id`.

`--ask` is refused without a terminal, as when an agent or a script runs `add`.

When the default branch has no `.temet-work/config.toml`, `add` writes one with each key's
comment, commits it on the branch `temet-work/config` in a worktree it makes inside the
checkout's git folder and removes afterwards, pushes the branch, and opens a pull request,
`Add temet-work's project file`, through `gh` or `glab`. The pull request belongs to no
issue, so the loop never merges it: you review and merge it. Until it merges, the project
runs with every key's default. `add` then writes the machine file whole, with the project's
`[[project]]` entry and, when the answers name new ones, the new `[[group]]` and `[[agent]]`.
It prints a line for each step: the clone, the pull request's address, and the project added
to the machine file.

`--print` writes nothing, makes no checkout and opens no pull request. It prints the project
file it would propose, under `# .temet-work/config.toml of the repository`, and the machine
file as it would leave it, under `# ~/.config/temet-work/config.toml`. Given a repository
with no checkout here, it reads a shallow copy of the default branch's head, made beside the
machine file and removed after, so the project file it prints says what the repository says,
as `add` will: its CI and its setup.

### temet-work new

```
temet-work new REPOSITORY [the flags of add]
```

`new` is for a project that has no repository yet. `REPOSITORY` is in the form `repo` takes,
such as `github:ankh-morpork/rota`. `new` asks the questions `add` asks, and `--path` must
name a folder that is not there yet. It then makes the repository on the code host with `gh`
or `glab`, writes `.temet-work/config.toml` in a new checkout at that path, with `ci = false`
and no setup, commits it on `main` as the repository's first commit and pushes it, since an
empty repository has no branch a pull request could merge into. Last, it writes the machine
entry as `add` does.

### temet-work check

```
temet-work check [--config FILE]
```

`check` reads the machine file, this machine's or `FILE`, and each project's
`.temet-work/config.toml` at the head of its default branch, after a fetch in the project's
checkout. Without starting an agent, it prints each project with its checkouts, authors and setup,
each agent with the program and arguments it would start, each group with its stages,
milestones and agents, each `[[route]]` with what it starts on each machine and what is never
used (`docs/configuration.md`, "Routes"), and each `[[account]]` with its runtime, machine and
folder:

```text
/home/vimes/.config/temet-work/config.toml: Projects
  rota: github:ankh-morpork/rota
    /home/vimes/src/rota on this machine: 3 authors, each in a worktree of it under /home/vimes/.local/state/temet-work/worktrees/rota
    its .temet-work/config.toml at 54bd538beac7: tracker github, ci true, merge squash, setup uv sync, briefs none
Agents
  deep: claude opus high: claude --permission-mode auto --model opus --effort high '<the agent'\''s brief>'
  coder: codex gpt-5-codex medium: codex --approve-for-me --model gpt-5-codex -c model_reasoning_effort=medium '<the agent'\''s brief>'
Groups
  watch: does refine, author, review, arbitrate for rota; milestones Next; 1 refining at once; refiner deep, author coder, reviewer deep, arbiter deep
Accounts
  work: claude on local, folder /home/vimes/.claude-work
Readiness
  Runner herdr: ready
  GitHub token: accepted
  Sign-in claude: signed in
  Sign-in codex: signed in
  Database: ready
Every value is true of this machine.
```

Then it names each value that is not true of this machine, under `Not true of this
machine:`, one line each: a checkout that is missing or is not a checkout of the project's
repository, a runtime whose program does not run here, a model, effort or permission its
runtime does not take, checkouts that would have two authors share a path, an account on
this machine whose folder does not exist, and a project file that does not read. It exits 1 when it names one, and 0 when every value is true. It
exits 2, naming the reason, on a wrong command line or a machine file it cannot read. The
daemon refuses a machine file with any of these at start and on each save, except the
project file: one that does not read is listed as a problem, and its last good values stay.

`check` starts each `[[extension]]` of the machine file and asks it what it is, as the
daemon does at a start, so an extension's id counts as a runtime or a runner of this
machine. It makes no call the extension lists in its `acts`. One that cannot start, or that speaks another family or another major version, is
named under `Not true of this machine:` and `check` exits 1.

The readiness checks run only when you invoke `check`. A failure appears once under
`Not true of this machine:` with its fix. The other checks still run.

| Result | What to do if it fails |
|---|---|
| `Runner herdr: ready` | If herdr-core did not answer, run `hc server start` and `hc server status`. Check `HC_TERMINAL_SOCKET`. |
| `Runner tmux: ready` | If `tmux -V` failed, install tmux and put it on `PATH`. |
| `GitHub token: accepted` | For `missing`, set `GITHUB_TOKEN` or `GH_TOKEN`. For `refused`, replace the token. For `rate limited`, wait for the reset. For `could not verify`, check the network and `GH_HOST`. |
| `Sign-in claude: signed in` | For `signed out` or `could not verify`, start `claude` and run `/login`. |
| `Sign-in codex: signed in` | For `signed out` or `could not verify`, run `codex login`. |
| `Database: ready` | Start PostgreSQL and check `[store] database` against [setup](user-guide/setup.md). For `Database: missing FILE`, run `temet-workd migrate --config PATH` with the machine file shown. For incompatible history, verify the database and build before migrating. |

The runner comes from `[settings] runner` or the build default. A runner extension
prints `Runner NAME: verify the runner manually on this machine`. A GitHub host or a
GitHub tracker in a project's file triggers one token check across all projects.
It checks the signed-in user, so an accepted token may still lack access to a repository.

Each distinct agent runtime gets one line in the current shell's environment.
An account folder is checked separately. Gemini, opencode, Antigravity CLI and
runtime extensions print `Sign-in NAME: verify sign-in manually on this machine`. Manual checks leave
the exit status unchanged. The database check reads the migration ledger without
applying migrations. After a fix, rerun `check` with the same machine file.

### temet-work ext install

```
temet-work ext install [--config FILE] [--secret NAME=REF]... PATH
```

`ext install` adds a runtime, a runner or a tracker from outside the repository to the machine
file, with what you agree it may have. `PATH` is its `temet-ext.toml` or the folder that holds
it (`docs/extensions.md`, "Manifests and grants"). It shows what the extension is, the program it
runs, the hosts, programs, paths, variables and secrets it asks for, its calls that change
something, and what this machine can hold it to. Each path that is a link is shown with where it
leads. Then it asks where each secret is, as `env:NAME` or `file:PATH`, unless `--secret` says
so, and an empty answer leaves that secret out. A secret written out is refused and not repeated.

```text
$ temet-work ext install ~/clacks
clacks 0.1.0, a tracker extension that speaks tracker/1.13
Runs: /home/vimes/clacks/clacks
Hosts it says it reaches: none
Programs it starts: none
Reads: ./watch.json, which is /home/vimes/clacks/watch.json
Reads and changes: none
Variables of the daemon's: none
Secrets sent with each call: CLACKS_TOKEN
Calls that change something, refused in a read-only run: tracker.close; tracker.comment
On this machine: Landlock holds it to the granted paths and programs, and refuses TCP when no host is granted; which host it reaches, UDP and a command's arguments are shown and not enforced
It can also read, whatever is granted: /lib, /lib32, ...
Where is the secret CLACKS_TOKEN? env:NAME or file:PATH, or nothing to leave it out: file:/home/vimes/.clacks-token
Add clacks to /home/vimes/.config/temet-work/config.toml with all of this? yes or no: yes
added clacks to /home/vimes/.config/temet-work/config.toml; the daemon starts it when it starts again. ...
```

Only `y` or `yes` adds it. Nothing of the extension runs before that. When the manifest or the
machine file has changed since it was shown, nothing is started or written. Otherwise the
program is started once as it was shown, with its grants, and asked what it is. The file is
written only when that works and neither file has changed meanwhile. Each grant is written out
in `[extension.grants]`, where you can narrow it (`docs/configuration.md`, "An extension with a
manifest").

The extension's files are not copied, and what you agree to is its manifest, not the content of
its program. Whoever can change those files can change what runs, so keep them where only you
can write. A changed manifest still gets no more than the grants you agreed to.

A build needs only the bridge of the extension's family, and refuses a family it has no bridge
for. It needs a terminal and refuses an agent's shell. It exits 1, saying why, when the manifest
cannot be used, when you do not agree and when the file already has an extension of that id.

### temet-work ext test

```
temet-work ext test [--project NAME] [--writable KEY] [--secret REF] [--env NAME]... PROGRAM [ARG...]
```

`ext test` checks a runtime, a runner or a tracker from outside the repository before a
machine file names it (`docs/configuration.md`, "Runtimes, runners and trackers from outside
the repository"). It starts `PROGRAM` with its arguments, asks it what it is (`discover`),
and runs that family's contract checks from `temet-work-conformance` through the subprocess
bridge, as the daemon would speak to it. The checks bring their own briefs and starts; no
daemon, herdr-core or network is used. A runner is checked in the current folder, with
`cat` as the program it starts.

A tracker is checked against the project `--project` names, which must have open issues and
an open milestone; without it, `ext test` says `fail: a tracker is checked in a project: give
--project NAME`. With `--writable KEY` the checks also file an issue in the project, and
retitle, comment on, close and reopen issue `KEY`; without it they only read, so a real
project is left as it was. `--secret REF` says where the tracker's token is, `env:NAME` or
`file:PATH`, as the machine file's `secret` does. The three options are refused for a
runtime or a runner.

A `temet-ext.toml`, or the folder that holds it, can stand in place of `PROGRAM`. Running the
command is what grants that extension the following, for this one run. Nobody is asked, and
nothing is saved.

| Asked for in the manifest | Given by `ext test` |
|---|---|
| `net`, `commands`, `read`, `write` | All of it. Where Linux has Landlock the program is held to it, and may change the `write` paths. Elsewhere it runs as you. Read the manifest first. |
| `env` | None of it, unless `--env NAME` names the variable. Repeat `--env` for more. A name the manifest does not ask for is refused. |
| `secrets` | None, unless `--secret REF` says where the one secret it asks for is. It goes with each call after `discover`. |

The program always gets the fixed `PATH` and `LANG`, and nothing else of your shell. `--env` is
refused with a `PROGRAM`, which gets `PATH`, `HOME`, `LANG`, `TMPDIR` and `XDG_RUNTIME_DIR`
as an entry with `command` does. A tracker without `--writable` is held to a read-only run, so
a call in its `acts` is refused and not made.

```text
$ temet-work ext test tests/ext/runtime/nobby
pass: tests/ext/runtime/nobby, harness/1.0
$ temet-work ext test tests/ext/runtime/nobby --drop-model
fail: harness contract: the brief's model reaches the program
$ temet-work ext test --project night-watch --writable 2 tests/ext/tracker/clacks
pass: tests/ext/tracker/clacks, tracker/1.11
```

It prints `pass:` and exits 0 when every check passes. It prints `fail:` on standard error
and exits 1 naming the check's step that failed, or why the program could not be checked: it
did not start, did not answer `discover`, or speaks a major version this build does not.
It exits 2 on a wrong command line.

## The status page

The daemon serves a read-only page for the people who filed the issues when the machine file
sets `web` to an address and port (`docs/configuration.md`). Without `web` it opens no TCP
port. The address is read at start, so a change to it applies when the daemon starts again.

```
temet-work web-token [--new]
```

`web-token` makes the page's token file, `$XDG_CONFIG_HOME/temet-work/web-token`, else
`~/.config/temet-work/web-token`: 256 random bits as hex, readable by you alone. It prints the
file's path, not the token. When the file is there it refuses and exits 1; `--new` replaces
it. The running daemon reads the file again for each request, so the new token counts at once
and the old one is refused from then on: an event stream opened with it ends within 15 s, at
its next keepalive. With `web` set, the daemon does not start while the file is missing, can
be read by others or belongs to another user, and prints one line that names the cause. A
file that later goes missing or opens to others lets no request in until it is put right.

The page takes its own token only. The TCP transport's token, and any other, is refused. Give
it as `Authorization: Bearer TOKEN`, or open `http://ADDRESS:PORT/?token=TOKEN` once: the
answer sets an HttpOnly, SameSite=Strict cookie that holds it and sends the browser to the
same address without it.

| Path | Answer |
|---|---|
| `/` | The page |
| `/events` | The page's body as a server-sent event stream (`page` events): sent at once, and again each time it changes; and an `alive` event whenever 15 s pass with nothing else sent on it, whose data is that time in milliseconds |
| `/view.json` | What the page is made from, as JSON |
| `/health` | For a monitor, and the one path that needs no token: `{"store":"ok"}` with 200 while the daemon's store answers a round trip that writes nothing, and `{"store":"no answer"}` with 503 when it has not answered within 2 s or the check before it has not ended |
| `/page.js`, `/page.css` | The page's script and style |
| `/archivo-regular.ttf`, `/archivo-semibold.ttf` | Archivo, the typeface the desktop app uses |

`/health` takes GET or HEAD, with no query. A request to it starts one store round trip, and
no other starts until that one has ended, so a store that hangs is asked once. An idle daemon
makes none. Any other path without the token gets 401 and an empty body. A client has 10 s to send its whole
request head, however slowly it sends it; at 10 s it is answered as one without the token.
The page answers at most 64 connections at once, each event stream among them; one past that
is closed unanswered, and a stream whose reader has gone frees its place at its next
keepalive. A method other than GET or HEAD gets
405, and any other path, or a query other than the token, gets 404. The page reads no body and
runs no command. Every answer carries `Cache-Control: no-store`, `Referrer-Policy: no-referrer`
and a `Content-Security-Policy` that lets only the page's own script, style and typeface load.

For each project the page shows, first, what waits on a person: each decision not yet past its
issue's merge, with its number, question, the option taken, its cost and whether a person
overturned it; each approved pull request that waits for a person to merge it, as
`merged_by = "person"` asks; each issue or project with a problem, without the problem's text; each issue a
person stopped; and whether the daemon is held. Then each open issue with its title, stage,
when it last changed and its pull requests, and the issues done in the last 14 days, counted
to the time the page is sent, so an issue leaves the list on its fifteenth day even when nothing
has happened since. An issue the daemon first heard of closed, such as a Depends-on target
closed before it knew it, was not done here and is not listed. The page sends each time in UTC, and its script shows it in the
reader's own time zone. When nothing waits on a person, that section is left out. Each issue and pull request links to its page on
the tracker or code host. A view that changes nothing the page shows sends nothing. A browser
that loses the stream, or hears nothing on it for two and a half keepalives, marks the page
stale in its header and reconnects.

The traffic is not encrypted. Put `web` on a private network, such as a tailnet address, or
behind a proxy that adds TLS. `docs/privacy.md` lists what the page shows and to whom.

![The status page on a phone, 375 px wide](images/status-page-375.png)

![The status page on a desktop, 1440 px wide](images/status-page-1440.png)

## Holding the daemon

`temet-work hold` holds the daemon until a person runs `temet-work resume`, and
`temet-workd --hold` starts it held (`docs/configuration.md`). While it is held:

- No issue is taken for refining, no author is placed in a work folder and no
  investigation starts. An investigation whose investigator never started gets none.
- Every issue is paused, as one that left its group's scope is: no agent starts on it, no
  fix is sent, no review round starts and nothing merges. An issue with a pull request
  merged is not paused: it still merges the rest and is closed, since stopping
  between repositories would leave main branches that do not match, and its agents work as
  without the hold, as when a refused merge sends it back to its author.
- Agents at work finish their turn, and their commands are still taken: an author's
  `ready` or a reviewer's verdict is recorded, and the step after it waits. Nothing waits
  on an investigator or an agent of a paused issue: none is reminded, none is stopped for
  sitting idle, one that ends does not count toward `starts`, and a message to one queued
  before the hold, such as a fix, waits until the resume. A person can then talk to such an
  agent in its terminal without the daemon typing into it. An agent stopped on a usage
  limit is still sent `continue` once its wait is over, since its turn is under way.
- The trackers still sync, and stops the loop
  asks for, such as of an agent whose step is over, still go out.
- A person's `move` is taken: the issue's agents are stopped and its folders released at
  once, and no refiner or author starts on it until the resume (see "Moving an issue").

The hold is an event in the log, so a restart keeps it and the time it began. `status`
begins with a line saying the daemon is held, since when, and that `temet-work resume`
lifts it; `status --json` gives `held`, true or false, and `held_since`, the time it began
or `null`. A `hold` while the daemon is held, and a `resume` while it is not, are refused
with the reason. On `resume` the loop takes issues and places authors at once, and the
next round starts what each issue's stage needs.

## Pausing one project

`temet-work pause PROJECT` pauses the automatic work of one project or area, and
`temet-work start PROJECT` starts it again. The other projects go on. While it is paused:

- No stage of its issues starts by itself: each waits for a person, as under
  `temet-work workflow ISSUE wait`, whatever the issue's own workflow says. A person starts one
  with `temet-work start ISSUE --stage STAGE`. That stage runs, and the one after it waits.
- None of its schedules runs, no warm session starts, no summary of its issues is asked for and
  no eval case of it runs. A group starts no investigation when every project it takes issues
  from is paused.
- Agents at work finish their stage. An issue with a pull request merged finishes, as under a
  hold.
- Its tracker still syncs.

A pause is an event of the project, in the database every daemon shares, so it holds on each
machine and through a restart. An issue that waits says "the project's automatic work is
paused". `status` gives the time it began beside the project, and `status --json` as the
project's `paused_since`, left out while it works by itself. Pausing a paused project, and
starting one that is not paused, are refused with the reason. `hold` and `resume` change no
project's pause: after a `resume` a paused project stays paused.

## Moving an issue or milestone in its saved list

Run these commands as a person on the daemon that holds the project's claim.

```sh
temet-work order watch --issue 12 --milestone 2 --before 9
temet-work order watch --milestone 2 --after 5
```

The first command moves issue 12 before issue 9 in milestone 2. It edits the `order`
record at `issues/2`. The second moves milestone 2 after milestone 5 in the `milestones`
record of the same kind. In either form use one of `--before N` and `--after N`, or
omit both to move the item to the end. Use positive numbers. A title that reads “2”
does not identify milestone 2.

The client reads the selected key's version once (zero for a missing key). The same
answer names the configured tracker repository, which can differ from the project ID
and the code host. A single `repo` read supplies numbered milestones, open issues and
any recently closed issues. The moved item and its anchor must both be in the selected
list in that snapshot. A missing member, repeated flag, self anchor, unsupported
snapshot or failed read stops the command before any write.

The client sends a single `order` command with the read version in `expect`. The
owner checks the version before editing. It keeps the first occurrence of each saved
ID, including entries absent from the snapshot. It appends missing members in snapshot
order, open issues before closed, then places the moved item once. Decimal strings
and numbers with the same value become one JSON number. The milestone list keeps
other nonempty strings, including titles and the desktop's `none` card. Issue lists
require numbers or their decimal strings. A malformed list stays untouched.

If the project has no saved records yet and milestone 2 contains just issues 9 and 12,
the first command returns a record like this.

```json
{"reply":"records","records":[{"project":"watch","kind":"order","key":"issues/2","version":1,"at_ms":1764770000000,"body":[12,9]}],"next":null}
```

If another window edits that list first, the CLI reports
`refused: changed (current version 4): the record changed since it was read` for
version 4. Inspect the list before trying again. There is no automatic retry or force
option. An edit sent without `expect` gets `order needs the list version it read`.
A daemon refusal exits 1. A transport error or invalid client input reports
the reason and exits 2. An agent, a missing person token, a non-owner daemon and a
daemon without a store cannot save the move.

Followers see the usual command progress from pending to done or refused. A successful
commit publishes the same record as `set_record` once. The same digest rule applies
to identical edits. If a commit fails, the caller sees the store error and followers
see `the store did not keep the command`. The previous list stays in place.
No tracker membership changes. Saved milestone order affects display. The scheduler
still follows group priorities and dependencies when it uses an issue list.

## Running a milestone

A milestone is worked with its group until a person runs it (`docs/configuration.md`, "A
milestone's run"). `temet-work milestone run PROJECT MILESTONE` runs it: its open issues start
in the order a person kept them, as many at once as the group allows. For example,
`temet-work milestone run watch 2 --until plan-review` allows planning, its review
and any revisions. An issue waiting to implement shows `2 runs only to plan-review`.
Choose an exact name from the project or any issue flow in that milestone. Each issue
can run that stage and its transitive predecessors, including revisions. Parallel
siblings wait. An issue whose current flow lacks the name can finish. A partial
merge finishes, and later commands wait if they fall outside the cutoff.
Run again without `--until` to clear the limit. Issue workflow stops still apply. The loop words `refining`,
`working`, `in_review` and `merging` keep their meanings. If a flow uses a loop word
for a different stage, prefix the stage name with `flow:`. For example, if the merge
stage is called `in_review`, `--until in_review` stops after review and
`--until flow:in_review` allows the merge. The daemon resolves the name when it
accepts the command, including a run set for later. Double the prefix for a literal name such as `flow:check` by writing `flow:flow:check`.

`pause` starts nothing new and leaves agents at work to
finish; `resume` lifts a pause and nothing else; `stop` leaves the open issues waiting for a
person, and agents at work finish their stage. `run` lifts a pause or a stop. A hold of the
daemon wins over all of them.

Each takes `--at TIME` to set the action for later: `hh:mm` is the next such time, and
`yyyy-mm-dd hh:mm` a day and a time, both read in the local time of the machine that types
them. The daemon does it when its clock passes the time, once; a time already past is done at
the next pass. A second `--at` for the same action replaces the first, and
`temet-work milestone PROJECT MILESTONE --cancel ACTION` takes it back. Up to four times
are kept for a milestone, one for each of run, resume, pause and stop.

The commands are a person's, and an agent's is refused. Refused too: a project or milestone
that is not there, a `pause` of a milestone already paused or stopped, a `resume` of one that
is not paused, a `stop` of one already stopped, an unknown `--until` (the refusal lists valid inputs), and a `--cancel` with no time set. The MCP server offers `milestone_run`,
`milestone_pause`, `milestone_resume`, `milestone_stop` and `milestone_cancel` at `--allow act`,
with an `at` argument in the same two forms. `status --json` and the view give each milestone's
`run`: its `state` (`with_group`, `running`, `paused` or `stopped`), `since_ms`, `until` and the
`pending` times. For a named run, `run.until_stage` holds the exact name and
`run.until` is null. A scheduled run has `run.pending.run.at_ms` and the same
target fields, for example `"until":null,"until_stage":"plan-review"`. A loop
word goes in `until`. With no name, `until_stage` is omitted. Pause, stop and
resume keep the active target.

## An agent at its usage limit

The daemon reads no usage. It starts every agent under the login that is current on its
machine, or under the first `[[account]]` its `account` setting lists, and learns that an
account is at its limit when an agent's turn ends on one.

When an agent's turn ends on a usage limit, the daemon types `continue` into it 15 minutes
later. When that turn ends on a limit too, it waits 30 minutes, then 60, and then 2 hours
each time after that. A turn that goes through starts the count again. The reset time in
the error line is not used, since the login may have changed by then. An error line is a
usage limit when it says `limit` or `quota`, and does not name the context, `disk quota` or
`disc quota`.

The wait is counted from the time the error was logged and the number of limit errors in a
row, both kept with the agent, so a daemon started again sends `continue` at the same time.
While it waits, the agent is not reminded or stopped, and messages for it wait too. Its
account is paused on every machine: no other agent starts on it, and one of the agents stopped
on it is sent `continue` first, until a turn goes through or is read as still running after
3 minutes. Agents on other accounts and
runtimes start as before (`docs/architecture.md`, "Who coordinates"). `status` lists the agent under Problems with its
error line and when `continue` goes.

Logs from older builds may hold `UsageRead` and `LimitReset` events. They are read and
change nothing.

## Moving an issue

Run `temet-work move ISSUE STAGE` outside an agent’s terminal. Choose the exact name
from the issue’s `moves` list, in the order of its effective flow. This includes stages
defined just for that issue. The desktop Move menu uses the same list. A board drop
needs an unambiguous destination in that column.

For example, at version 7 of an issue in planning, run
`temet-work move watch#12 review --expect 7`. On the default flow this interrupts
`plan` and records that round and the unfinished `plan-review` and `implement` rounds
as skipped. With no pull request the reply reads
`watch#12 is at review, round 1, waiting for a pull request`.
To return, run `temet-work move watch#12 plan`. Planning opens at round 2.
Each downstream stage gets its next round when work reaches it. A stage visited
for the first time starts at round 1. Earlier results and unrelated parallel work stay.

The CLI and the MCP `move` tool send the issue, stage and version guard. Without an
explicit version they read the current one first. Use `--force` for an unconditional
version guard. An agent, a stale version, an unknown name, the current stage, a closed
issue or a merge already issued or partly complete gets a refusal. A move can still
cancel a merge during its preflight reads.

`new` and `ready` return the issue to the planning and author queues respectively.
These aliases also restart a running refiner or author. Use the listed `flow:` spelling
when a name collides with a loop word, for example `flow:ready` for a planning stage
named `ready`. A name beginning with `flow:` gets another `flow:` prefix.

A move stops displaced sessions and releases obsolete folders. Returning to planning
clears the current plan. Returning to implementation keeps the plan and resets its
checks. The reply lists detached pull requests, which stay open on the code host.
A move that keeps implementation’s result also keeps its pull requests.

Holds, workflow settings, dependencies, stops and machine capacity still govern
starts. Skipped stages supply no approval, successful check or pull request. The issue
shows missing inputs. To supply one, return to the stage that produces it.

## Warming a stage

A project with `warm` on keeps a warm session for each of its session stages, which the stage's
agents start as forks of (`docs/settings.md`, "Warm sessions"). `temet-work status` lists them:

```
Warm sessions
  watch plan: ready until 2026-12-16 11:40 UTC
  watch implement: cold since 2026-12-16 09:05 UTC
```

`view` carries the same in each project's `warm` list: the `stage`, its `state` (`warming`,
`ready` or `cold`), `cold_at_ms`, the time it goes or went cold, and its `version`. A stage whose
session failed, or that can have none, has `why` instead of the time.

`temet-work warm watch plan` makes the stage's warm session again now. The command is refused
for a project that keeps none, for a stage that is not a session stage, while one is being made,
and from an agent. The MCP tool `warm` under `--allow act` takes `project` and `stage`, or
`project` and `off: true`.

## Starting a named stage

After a workflow stops at `plan-review`, run `temet-work start ankh#12 --stage implement`
to prepare the worktree and start the author. The stop then reads `past` and still
holds review. With `runs = false`, use `--stage plan` for the first session.
Use the name shown in the issue's stage list for a custom workflow.

Each stage row in the issue detail has `can_start`. When false, `start_refusal`
explains what prevents a start. The daemon checks again when the request arrives.
On an open issue the named stage must be due. Dependencies, capacity, disk limits,
milestone controls, a hold and a person's stop still apply. Use the daemon that
holds the issue claim. A live author can receive a pending fix once. A replacement
fix needs a new request while the workflow waits.

The CLI reads the issue version and sends `start_stage` once with the issue, stage,
`expect` and a client id. Supply `--expect VERSION` to use a version already read.
A stale request returns `changed` and the current version. Check the detail again
before trying again. `--force` skips only the version comparison. Watchers see
pending and then done or refused by client id. Success confirms the request was
saved. Check Problems for failures during preparation or launch.

### Starting reviewers or an arbiter

Run `temet-work start ankh#12 --stage review` to start the reviewers who still
owe a verdict in this round. The daemon skips anyone already running, stopping
or waiting for a launch. If a ruling is due, the same command starts only that
stage’s arbiter. Under `wait`, request the ruling separately after the dispute.
The request leaves `runs` and `until` unchanged.

A plan review such as `--stage plan-review` uses the plan and the readers folder.
For code review, each unmerged repository needs an open pull request with a
known head. The stage row names a missing pull even while the author is working.
A draft, a conflict, red main or failed, unknown or unfinished required checks
block a manual start. The daemon reads the pulls on its usual schedule, including
while the submission waits. Viewing the issue makes no extra request.

An accepted request can run the outstanding rebase, stage checks and bug test
before the reviewers start. After a rebase the daemon waits for the new head’s
checks. A failed stage check follows the workflow’s usual failure route. A stop,
a replacement push or a new round ends the permission for outstanding starts.
If all reviewers have voted or are busy, check the stage row before trying again.

### Running one command

Use `temet-work start ankh#12 --stage integration` to run the named command once.
It uses the configured machine and its project checkout. Before a worktree exists
it uses the default branch. After implementation it needs the current pull request
head. A replacement head needs a fresh request while the workflow waits.
The check runs once if the command succeeds. Each has the stage's time limit.
The issue keeps the result and output tail. A failure follows `on_revise` or
appears in Problems.

After merge, use the name of the due command, for example
`temet-work start ankh#12 --stage deploy`. If several repositories owe it, the
first due repository in the issue's order gets the request. Its project queue
can combine compatible, eligible requests at the newest covered merge commit.
A failure reopens the issue and names the stage in Problems. The issue closes
after all required stages in every repository pass.

To run a stage that failed after the merge again, remove the cause and start it by
name, for example `temet-work start ankh#12 --stage deploy`. It runs at the same
merge commit, with the command the stage list has now. Problems prints this command
above the output, the project's list of what needs a person offers the same start,
and so does the issue's pane in the app. When the run passes, the problem goes and
the issue moves on to its next stage or closes. When it fails, the issue stays open
and Problems shows the newer output. Nothing runs a failed stage again by itself,
but a run of the same stage for a later merge still covers the issue when its
command and settings match.

A later stage is refused until the failed one has passed, because it relies on that
result. The refusal names the failed stage, as in `this command is not due after
merge: deploy failed, so start deploy again and let it pass first`. If you have put
a new stage before the failed one, start the new one first, then the failed one. If you have removed the
failed stage from the list, put it back before you start another.

A request can wait behind another command. Check the stage row before trying
again. A pending or running command cannot be started twice. The request leaves
`runs` and `until` unchanged, so the next gated stage still waits.

### Starting the merge

Run `temet-work start ankh#12 --stage merge` to merge an approved issue whose
workflow waits. Use the name of the merge stage in the issue's stage list, such as
`land`. The daemon runs the stage's check on its configured machine, as it does for
an automatic merge, then merges the reviewed head. Starting the stage does not
count as a check result. An issue whose plan changes nothing has no pull request: the
same command closes it with its finding (see "A plan that changes nothing").

The stage row and the command refuse the start for the same reasons:

- A repository has no open pull request or its head is unknown.
- A pull request is a draft or conflicts with its base.
- Required CI has failed, is unfinished or unknown, or the default branch is red.
- The review has not approved the change.
- The merge check is already running or an earlier start is still pending.
- The check's machine has no checkout, disk space or free command slot, or does not
  accept the project.
- `merged_by` is `person`. Merge on the code host in that case.
- The daemon is held, or a person stopped the issue.
- The daemon that got the request does not hold the issue's claim.
- The issue's milestone is paused or stopped, or its run ends before the merge stage.
- A dependency is still open.

While an approved issue waits, the daemon keeps reading its pull requests on the
schedule it uses during review, so the row shows a new conflict or CI result. Viewing
the issue makes no extra request. A push during the wait sends the change back for
review of the new head.

One start covers every open pull request of the issue. They merge in the plan's
order, each after the main pipeline of the previous repository passes. If the
default branch moves, the check runs again on the new head under the same start.
When another issue is using the repository's merge check, the start waits for its
turn. When a start ends before its check runs, the next issue in that repository
takes the check. Failed reads of the code host appear in Problems and are tried again
after one minute, doubling up to thirty. If the answer to the merge call is lost, the
daemon reads the pull request on the same schedule until it shows the merge. It sends
no second merge call.

A start ends when the last pull request merges. It also ends without merging when
the check fails, the code host refuses the merge, a pull request closes or gets
a new head, the approval is overturned or a person stops or moves the issue. A failed
check leaves the pull request open and records its output on the issue. The author's fix then
waits for its own start. During a hold the start stays pending, and the merge is
checked again after `temet-work resume`.

The start leaves `runs` and `until` unchanged. A `run` stage after the merge waits
for `temet-work start ankh#12 --stage deploy`, and the issue stays open until
that stage passes.

### Discussing a closed issue

Run `temet-work start ankh#12 --stage plan` to ask about a closed issue, even
one that never had an agent. Choose any session name in the stage list, including
a worktree stage such as `implement`. Review, command and merge stages cannot
start discussions.

The daemon starts a fresh session with the stage's settings in the project's
readers folder on the selected machine. A shared checkout there may differ from
the code at closure. The brief asks the agent to wait for your questions and
leave files unchanged. The usual runtime permissions still apply. The daemon
refuses changes from this agent, including if someone later reopens the issue.

The issue stays closed with its outcome and workflow history intact. A discussion
needs a configured group, a reachable readers folder, disk space and a free
session slot. A hold, a person's stop or another pending or live session on the
issue blocks it. The issue owner can start it, or the project owner when the
issue is unclaimed.

Use `temet-work stop AGENT` to end the discussion without stopping work on
the issue. The daemon sends no reminders or automatic follow-up turns. After
a restart it can find a surviving terminal by its labels. Check Problems for
an interrupted or failed launch. Once the attempt has settled and the terminal
has ended, use the same command to start a new discussion.

## Cleaning up finished work

Run `temet-work tidy watch --dry-run` to see what would go on each machine
with a checkout of `watch`. Leave out `watch` to cover all projects. The
preview reads the machines and the code hosts. It sends no signals, closes
no tabs, changes no branches and leaves no cleanup record.

Run `temet-work tidy watch` to check again and apply the selection. Multiple
author slots in a checkout count once. The daemon must hold the project
claim for a named project and the global claim to apply a cleanup or
preview all projects.

* A branch needs evidence that the daemon created it and merged its pull
  request in this round. A tracker close or a merge by someone else is
  insufficient. The worktree must be gone before the local branch goes.
  A checkout using the branch, a changed origin or a tip that differs
  from the merged pull's head protects the local ref. This keeps an
  unpushed commit even if the worktree has gone. An open pull or merge
  request protects both its source and destination branches, locally and
  on the host.
* GitHub and GitLab check the source repository, merge, open requests and
  current branch. A remote that deletes branches on merge handles its own
  cleanup. Otherwise a conditional push removes the verified head once
  across machines. A new commit invalidates the push. The daemon checks
  its claims and the issue round again before deletion. Reopening the
  issue cancels pending deletions even if the commit is unchanged.
* On machines running herdr, tidy removes finished terminals only when
  every member of the tab belongs to the selected finished agents.
  Active, mixed and recovering tabs stay open. A leftover process must
  match an agent whose terminal the daemon closed and which is absent
  from a complete inventory. The core ID must match the one recorded at
  launch, even if the socket and machine name match. Tidy sends SIGTERM,
  waits five seconds once for the machine, then sends SIGKILL only to
  the same surviving processes after checking the inventory again. If the process identity
  becomes unreadable, tidy reports a failure and keeps the launch record
  for the next run.

The reply names each machine, what went, what stayed and any failures.
A shared remote appears once. For example, `lancre: nothing to clean`
means the machine had no targets. An unreachable checkout gets a
`failed` line with what to check. Other machines still run. The daemon
records one result per machine on an apply. If the daemon stopped during
a write, check the affected items by hand. Tidy skips targets whose
earlier outcome is uncertain.

## Stopping one agent

`temet-work stop AGENT` stops one agent, as `status` names it (`author-3`). The daemon
stops and removes the agent's terminal at once. A stop that fails, as when the terminal
service cannot be reached, is tried again a minute after the last try, and Problems lists
`stop AGENT` with the reason until it works; a stop answered with the terminal gone or
unknown ends the agent. The reply says the terminal is being stopped and what the stop holds
back, and names the first try's failure when there was one.

For a discussion, Stop affects only its terminal. The command may still print
the workflow warning about having to start the issue again. You can disregard
that warning for a discussion.

For a workflow agent the following rules apply.

- Nothing waits on the agent: it is not reminded, not stopped for sitting idle, and gets no
  fix, review round or `continue`. A message queued for it is dropped. Its end does not
  count toward `starts`, since it did not give up its step. A command it still sends while
  its stop keeps failing is refused, apart from `status`, `issue`, `screen` and `settings`.
- No agent starts on its issue, whatever the role: no fresh refiner, author, reviewer or
  arbiter, and no author is placed on it if it becomes ready again. The issue keeps its
  stage, work folders, plan and review rounds.
- The issue's other agents carry on. A reviewer still running gives its verdict, and an
  author still running hears its fixes and sends `ready`. The step after that waits when it
  needs an agent that is not running. The merge still runs, since stopping
  between repositories would leave main branches that do not match.

`temet-work start ISSUE` lets agents start on the issue again: the next round starts what
its stage needs, such as a fresh author in the issue's work folders. The agent a person
stopped stays stopped. If its stop is still failing, the daemon keeps asking for it each
round, and the fresh agent of its role starts once it has ended. A `start` on an
issue no person stopped is refused with the reason, and so is a `stop` of an agent this
daemon did not start, of one whose session has ended, and of one a person already stopped.

Stopping an investigator, which works on no issue, ends its investigation as the end of its
session does, and the group's next investigation waits `investigate_every`. There is nothing
to start again.

Both are events in the log, so a restart keeps them. `status` shows `stopped by a person` and
when on the agent's line, whatever state it is in, and the issue's line says it is stopped by
a person, names the agent and since when, and that `temet-work start ISSUE` lets it go on.
`temet-work issue ISSUE` says the same under `Stopped:`. `status --json` gives each agent
`stopped_by_person`, true or false, and `stopped_at`, the time or `null`, and each issue
`stopped`, the first agent a person stopped on it since it last started, or `null`, and
`stopped_since`. A view from a daemon older than this reads as nothing stopped.


## Refining an issue

`temet-work refine` lets a person correct an issue's title and say what they hold it to,
as the window's Refine dialog does with Save, and hand it to a refiner, as it does with
"Save and send to refiner". It is one event in the log, holding the issue, the new title
when it changed, the person's checks when given, and whether it was sent.

- The title is written to the issue in its tracker before anything is logged: GitHub
  by setting the issue's title through its REST API, Jira as the issue's summary. When
  the tracker refuses it or cannot be reached, the refine is refused with the tracker's
  reason and nothing is logged. Once written, `status`, `issue` and `status --json` show
  it at once. It is stored with control characters dropped and each run of spaces and line
  breaks as one space; an empty title is refused, and one equal to the issue's is not
  written again. A sync that still lists the old title just after the write, as Jira's
  search does for a while, does not put it back: the tracker part keeps the written
  title until a sync lists it or ten minutes have passed, after which an edit made in the
  tracker counts again.
- The person's checks are each a done-when and a proven-by, which may be empty. They are
  kept on the issue apart from the plan: a plan the refiner writes later does not change
  them. Each is stored with control characters dropped as a plan's checks are, and one with
  an empty done-when is refused. `temet-work issue` prints them under "Person's checks",
  and `status --json` gives them as `person_checks`. The refiner, author, reviewer and
  arbiter each find them in their brief (see "What a brief holds").
- A refine that changes nothing and sends nothing logs nothing, and the reply says so.

`--send` hands the issue to a refiner at once, whatever the group's `refining_at_once`. The
refiner comes from the group that holds the issue when that group refines, and otherwise
from the group that refines the issue's project and milestone, which then holds it while it
is refined:

- A new issue is taken for refining by the group that refines it, not by a group whose
  scope covers it but whose `does` leaves out `refine`.
- A ready issue goes back to refining. Its plan stays until the new plan replaces it, and
  the refiner's brief lists that plan's checks as the plan it replaces.
- On an issue whose refiner is still writing the plan, that refiner is stopped and a fresh
  one starts with the new brief. A plan the stopped refiner sends is refused.
- An issue that is working, being fixed, in review or with the arbiter goes back to
  refining. Its author, reviewer and arbiter are stopped at once. Once the new plan is in,
  the issue is ready and gets a new author as any ready issue does, from the group that
  authors it.

At any stage a send takes the issue back as a move does (see "Moving an issue"): every
agent on it is stopped and its step is over for good, its work folders are released and
given to no author, this issue's next one included, until its author has ended, and its
pull requests are dropped from the record and left open on the code host, with its points
to fix, approval, check results, waived review and review rounds, so the next change
starts at round 1. The reply names each pull request left open, to close there if no
longer wanted. Unlike a move to new, the issue keeps its plan, each check waiting, until
the new plan replaces it, and its group when that group refines. The send is logged as a move to refining, so
neither the end of an agent from before it nor that of an earlier agent counts toward
`starts`. A send is refused, with the
reason, while the daemon is held (resume it, or save without send); on an issue that is
merging or done, or that has a pull request merged, since a merge
is not undone and a done issue is worked again by reopening it in its tracker; on a new
issue no group's scope covers, or one that has left the scope of its group when that group
refines; on an issue no group refines, before anything is taken back, in the words of the
line it would wait with (`ankh#1 is not sent to a refiner: no group refines ankh's Next
issues, so none would plan it`); and when its refiner has no folder on the machine its
`machine` setting names. A refine without `--send` on such an issue still saves its title
and checks.

## Assigning an agent

The loop picks which agent works on each issue. A person can move an agent onto another
issue with `temet-work assign ISSUE AGENT`, and take one off its issue with `temet-work
unassign ISSUE AGENT`; the window's issue pane offers both under its actions button. Both
are a person's commands. An agent's is refused with `assign is a person's: AGENT is an
agent, and only a person assigns an agent to an issue or unassigns one` (or `unassign is a
person's: ...`). As for every command that changes something and names no agent, so is one
that carries an agent's secret or no person token. Each accepted one is an event in the
log, so a restart keeps who works on what.

`assign ISSUE AGENT` moves AGENT onto ISSUE. AGENT is a running refiner, reviewer or
arbiter of ISSUE's group that works on another issue of the same project. ISSUE's stage
must need that role now: a refiner while it is being refined, a reviewer while it is in
review with no approval in, an arbiter while it is with the arbiter with no ruling in. Then:

- The agent of that role ISSUE had is unassigned and stopped, as `unassign` does (below).
- AGENT works on ISSUE. Its step commands for ISSUE are taken, and those for the issue it
  came from are refused, as in `review for watch#9 is no longer reviewer-4's: a person
  moved reviewer-4 from it to watch#12; work on watch#12`.
- AGENT is sent the brief a fresh agent of its role on ISSUE would start with, after a line
  saying that a person moved it from its old issue to ISSUE and that its commands for the
  old one are refused. The brief reaches it when its turn ends, as fixes and next-round
  messages do. Until it has, the loop asks for it again after each batch, so a restart does not
  lose it, and a moved reviewer's verdict is refused. A message still waiting for AGENT
  about its old issue is dropped.
- The issue AGENT came from gets a fresh agent of that role at once, when its stage needs
  one now. It uses none of `starts`, since AGENT did not end there.
- AGENT's terminal stays where it is, with the labels it started with. `status`,
  `temet-work issue` and `status --json` say which issue it works on.

Every other assign is refused with its reason, and nothing changes. The refusals are:

- An author. It holds its issue's work folders and may be mid-edit in them, so moving one
  would leave two authors in one folder. The reply says that unassigning the issue's author
  starts a fresh one in its folders.
- An investigator, which works for its group on no issue.
- An agent that has ended, an id this daemon did not start, and an agent a person
  unassigned that is still being stopped.
- An agent already on ISSUE.
- An agent of another group, or one that works on an issue of another project.
- A role ISSUE's stage does not need now. The reply names the role it needs, as in
  `watch#12 is in review, round 1, so it needs a reviewer now, not a refiner`, or says it
  needs none, as for an issue in review whose approval is in.
- A paused issue: the daemon is held, or the issue left its group's scope. A pause means no
  work starts on it.
- An issue the daemon does not know.

`unassign ISSUE AGENT` takes AGENT, a running agent of any role but the investigator, off
the issue it works on, and stops its session at once, mid-turn too, as a person's stop
does. From then on:

- Its step commands for ISSUE are refused, as in `ready for watch#12 is no longer
  author-2's: a person unassigned author-2 from it, and its session is being stopped`. So
  is a choice on it.
- Nothing waits on it: it is not reminded, and its end does not count toward `starts`.
- While its stop fails, the loop asks for it again a minute after each try and Problems lists `stop
  AGENT`, as for any stop the loop asks for.
- No fresh agent of its role starts on ISSUE while it runs, so two sessions never do one
  step and an author's folder never has two writers. Once it has ended, ISSUE's stage gets
  what it needs: a fresh agent of that role when the stage still needs one, and nothing when
  it does not, as for a reviewer whose approval is in. A fresh author starts in the issue's
  own folders, on its branch and pull requests.

An unassign works on a paused issue too, since a stop starts no work. It is refused for an
agent that is not on ISSUE (the reply names the issue it is on, if any), one already
unassigned from it, one that has ended, an investigator, and an id this daemon did not
start.

The reply to an accepted assign names the agent ISSUE had and the issue that gets a fresh
agent. The reply to an unassign says whether a fresh agent starts once AGENT has ended.
`status` says who a person placed, as in `reviewer-4 on watch#12, assigned by a person`
and `author-2 unassigned from watch#12 by a person, stopping`, and `temet-work issue`
says the same on its agent lines. An agent that carries on the session of one whose program
was lost, as after a reboot, is shown as `author-4 on watch#12, resumed from author-3`, and
`status --json` gives it `resumed_from` (`docs/architecture.md`, "Who coordinates").
In `status --json` each agent carries `assigned` and
`unassigned`, and each issue carries `assignable`: the agents a person may assign to it
now, by the same rule `assign` checks.

## Reading a workflow's stages

To see what a session would receive now, run
`temet-work brief '#12' --stage review --json`. Quote the leading `#` so the
shell passes it on. If two projects have issue 12, give the full name, such
as `ankh-morpork/watch#12`. Use the stage name from the workflow, or
`'review (arbiter)'` for the arbiter of the review stage.

This person command works while the daemon is held. It starts no session,
sends no message and keeps no texts. Without `--json` it lists the sources
and sizes, then prints the prompt. The JSON object gives `issue`, `stage`,
`mode`, `bytes`, `tokens` and `parts`. Join the parts' `text` in order with
no separator to get the exact prompt. Each part gives its `source`, `bytes`
and estimated `tokens`. The mode tells you whether this would start a fresh
session, resume one or continue a running one. If a failed resume can start
fresh, `fallback` shows that prompt too.

`temet-work brief print ISSUE [--stage STAGE] [--json]` prints, for each stage of the issue's
workflow, every part of the text a session of that stage is told, in the order it receives
them, each under its source: the config folder's files, the work folder's files (`AGENTS.md`,
the rules, the stage's agent file and the stage's text in `.temet/flow.toml`), the project's
brief for the role (`.temet-work/briefs/ROLE.md`), the kept rules (`rule N`), mike's lessons
(`lesson:N`), then the engine's text: `temet_work_core::brief::write` for a stage the daemon
runs, and the parts `temet prompt --json` gives for a stage TemeT builds. The files are read
from the checkout the command runs in and from `CLAUDE_CONFIG_DIR` or `~/.claude`; the world's
part comes from the daemon. The loop's arbiter is the stage `review (arbiter)`. `--stage` prints
one stage, and `--json` prints the stages as a list of `{stage, parts: [{source, text}]}`.
For an issue, the daemon supplies the stage definitions and role text. A stage that
has started shows what it started with, even after an edit or clear. A pending
stage shows what would run now.

`temet-work brief check PROJECT [--at COMMIT]` runs the stage check on the project's newest
issue as context, using the project's stages. It prints each conflict with the path and line of each side, or that there is
none. With `--at` the checkout's files are read at COMMIT (the engine's own text is today's, and
TemeT's is not read). The check, `temet_work_core::stagecheck::check`, is a function of the
stage texts alone. It finds four kinds, each from a table of phrases, so a new kind of conflict
is a new row: `reopens` (a stage judges by something other than the stage before produced,
reopens what it settled, or is told to supply the fix the plan stage produced), `contradicts`
(one rule says to file an issue, another never to), `no exit` (work is sent back with neither
a cap nor a rule for work that has not changed) and `unanswered` (a situation the text raises
and nowhere answers: the author's session has closed, a session's work runs in the background).

## What a brief holds

A stage sees the completed steps in order, with the round, verdict or ruling,
checks and result where recorded. An author gets the plan and review results.
A reviewer and an arbiter also get each pull request's commits, patch from
the merge base and affected functions. From round two they see the patch
since the last completed review of that stage on the same pull request.
An empty patch means no change. An unavailable source names what was missing.

`context_budget` defaults to 28,000 estimated tokens. Count a token per four
UTF-8 bytes, rounding up once for the prompt and separately for each part.
The smaller of this allowance and the byte limit below applies. Older steps
and commits give way first. A line names each cut source and counts omitted
entries or gives the original size. If even the commands and notices cannot
fit, the preview explains why and the loop reports the problem without
starting the session.

Every brief, next-round message and fix message is held to 100 KiB (102,400 bytes). A
brief is one argument of the command that starts its agent, and Linux refuses one over
128 KiB; the two messages reach a running agent through herdr-core and add to its context.

A plan check or a person's check (its done_when and proven_by together), kept rule, review
point, point to fix
or author's reply of more than 1,000 characters is printed as its first 1,000 characters,
followed by `(cut here; temet-work issue ISSUE prints it whole)`, or for a rule
`(cut here; temet-work status prints it whole, under Rules)`, or for a closed issue's id
and title in an investigator's brief `(cut here; temet-work closed GROUP prints it
whole)`. One of 1,000 characters or fewer is printed whole. Each later line of one is
indented under it, so that none reads as another item of its list.

The parts of a brief take the room in this order:

1. The role's own text, its commands and the pull requests, whole.
2. The checks and the points it judges or answers, with the author's replies: the plan's
   checks, then the person's checks given with `refine`, then the round before's points.
   A refiner's brief lists the person's checks as points its plan must hold, and the
   checks of the plan a send replaces; an author's lists them beside the plan's as checks to
   hold too; a reviewer's as the person's checks, one the change does not meet being a point
   to block on; an arbiter's as the person's checks. A brief for an issue with no person's
   checks has no such part. When they
   do not fit at 1,000 characters each, each is cut shorter, to no less than 200 bytes;
   when they do not fit at that, the last are left out, and a line counts them and names
   `temet-work issue`.
3. For an arbiter, the latest review round, cut with a line saying so when it alone is too
   long. The checks before it leave it at least 16 KiB.
4. The latest kept rules that fit, after a line counting the others and naming
   `temet-work status`, which lists every kept rule whole under Rules.
5. For an investigator, the issues a person closed, one to a line: the first in the
   tracker's order that fit in the room the kept rules leave, none cut to fit, followed by
   a line counting the others and naming `temet-work closed GROUP`, which prints every
   one.
6. For an arbiter, the latest earlier review rounds that fit, each whole, after a line
   counting the others and naming `temet-work issue`.

Before the command it ends with, every brief but an investigator's says how and when the
agent records notes, and holds the notes on the issue its role needs: the latest `handoff` of
an agent of its role first, then for a reviewer every note of the authors, for an arbiter
those of the authors and the reviewers, and for a refiner of an issue sent back those of the
refiners before it. Each note is cut at 1,000 characters with `(cut here; temet-work notes
ISSUE prints it whole)`, the latest that fit are kept, and a line counts the rest and names
`temet-work notes ISSUE`. A next-round or fix message holds the notes others wrote on the
issue since the agent's last message, the same way. The last reminder before an idle agent's
session is stopped asks it for a `handoff` note. No brief or message asks an agent to write a
result, a finding or a handoff to a file: what it learns goes in notes, which reach the next
agent on any machine.

A next-round or fix message takes its room the same way, without rules. The `ready` an
author's brief and fix message end with lists one `--reply` for each point of the block,
and a block takes at most 300 points, so that list stays under 10 KB; for a block of more
from an older log, it gives the first and the last `--reply` and the number of points.
When the plain parts alone would take a text over the limit, as long `investigate`
settings can in an investigator's brief, the longest is cut, with a line saying so.
The command the agent reports with is never cut.

`plan`, `review`, `ready`, `rule`, `choose`, `overturn` and `refine` store their text with every
control character dropped but the line feed and the tab: ESC, NUL, VT, FF, BS, DEL and the C1
controls among them. A carriage return, alone or before a line feed, NEL (U+0085) and the
line and paragraph separators (U+2028 and U+2029) are stored as a line feed. Briefs,
messages, `temet-work issue` and `temet-work status` (rules and decisions) print text the
same way when it was logged before this. Briefs, messages and `temet-work issue` also
print the text a code host gives a point to fix that way, and briefs and `temet-work
closed` a closed issue's title. A choice keeps its question and each option on one line,
each run of spaces and line breaks in them stored as one space, so that `status` lists
the decision on one line and `--took` matches an option however it was wrapped.

## Schedules of a project

`temet-work schedule PROJECT` lists the schedules of the project's flow file and the ones in
your machine file for that project. [Schedules](configuration.md#schedules) explains the
entries themselves.

```sh
temet-work schedule watch
temet-work schedule watch test triage --event opened number=12
temet-work schedule watch match merged branch 'release/**'
temet-work schedule watch match opened number '["1*", "!12"]'
temet-work schedule watch report bells 4
temet-work schedule watch run bells
temet-work schedule watch off bells
temet-work schedule watch on bells
temet-work schedule watch gallery
temet-work schedule watch copy triage
temet-work schedule watch add triage
temet-work schedule watch add bells - < bells.toml
```

The list gives each schedule's source (project or personal), whether it is on, its next time,
its last run with the result, the run that waits in its queue with the reason, and the daemon
that decides its runs. Times are on the clock of the daemon that answers.

| Subcommand | What it does |
|---|---|
| `test NAME [--event KIND KEY=VALUE...]` | Says what a run would do now and what would keep it waiting, and starts nothing. Give `--event` to try a change on a schedule that starts on one. The change is not recorded. A field you leave out is named when the brief uses it. |
| `match KIND KEY PATTERN` | Tries one filter on the last 40 changes of that kind recorded for the project, newest first, with the captures of each match. `PATTERN` is one pattern or a TOML list of them. |
| `report NAME RUN` | One run's outcome, times, machine and what asked for it, then the kept log of a command, the note a session sent, or what the daemon did for an `issue` or `milestone` table. `RUN` is the number the list shows. |
| `run NAME` | Asks for a run now. It skips the schedule's time and its debounce. The run still waits in the one place the queue has, under the same overlap, `at_most`, hold and capacity rules. The answer says which run starts, or why it waits or is refused. |
| `off NAME`, `on NAME` | Stops and restores the decisions on a schedule. `off` drops the waiting run and any retry, and lets a run that has started finish. `on` starts counting from that moment. |
| `gallery` | The [schedules temet-work ships](configuration.md#schedules-temet-work-ships). |
| `copy NAME` | Prints a shipped schedule's `[[schedule]]` table for `.temet/flow.toml`. It writes nothing. |
| `add NAME [-]` | Adds a shipped schedule to your machine file under this project, at once and without a restart. With `-` it takes one `[[schedule]]` table of that name from standard input. |

`run`, `on`, `off` and `add` are a person's. The others are reads, and agents can use them.
Only the daemon that holds the project decides `run`, `on` and `off`, and another daemon's
refusal names it. The machine file belongs to the daemon that applies it, so send `add` there.
`add` keeps the rest of the file as it is and refuses a name the project already has.

`on` and `off` send the version of the schedule they read, as in
[Versions and command progress](#versions-and-command-progress). The version changes when the
definition or the switch does. A schedule with `enabled = false` in its file is changed there.

The MCP tools `schedules`, `schedule_test`, `schedule_match`, `schedule_report`,
`schedule_gallery` and `schedule_copy` are the six reads. No MCP tool changes a schedule.

On the socket the command is `schedule` with the `project` and a `verb`: `list`, `test`,
`match`, `run`, `report`, `switch`, `gallery`, `add` or `copy`.

```json
{"by":null,"command":{"command":"version","target":{"kind":"schedule","project":"watch","name":"bells"}}}
{"by":null,"command":{"command":"schedule","project":"watch","verb":"switch","name":"bells","on":false,"expect":"v1-ab12"}}
```

## Scheduled session results

From the scheduled session, send the result as standard input or name
a file in place of `-`.

```sh
printf '%s\n' 'All three lamps are lit.' | temet-work note --run "$TEMET_WORK_RUN" -
```

The client reads the session credential from its environment. The same
credential lets the live session use the commands that only read, except
those that are a person's, and change what its schedule's
[`allow` list](configuration.md#what-a-scheduled-session-may-change) names.
Anything else is refused with the reason, such as `schedule triage does not
allow file: its entry needs allow = ["file"]`. Only the
live session can finish that run. The first nonempty result (up to
1,000,000 bytes) ends the run and becomes its report, which the schedule's
[`report_on`](configuration.md#where-a-run-reports) can put in a comment. The daemon
refuses a second result, a missing credential or another run's id.
Issue notes use their own command form below.

## Notes on an issue

A note is what an agent, a person or an outside client learned on an issue, kept on the
issue so whoever works on it next reads it on any machine.

```
temet-work note ISSUE --kind KIND [--replaces ID] [--step N] -     the text on standard input, or a FILE
temet-work notes ISSUE [--kind KIND] [--stage STAGE] [--after N]
temet-work notes ISSUE --step N --as-read
temet-work notes --search WORDS [--project PROJECT] [--kind KIND] [--after N]
temet-work thread ISSUE [--after N]
temet-work timeline ISSUE [--after N]
temet-work decisions ISSUE [--after N]
temet-work runs ISSUE
```

`KIND` is `result` (what a stage's work came to, recorded before its last command),
`finding` (something the next agent should know), `tried` (an approach dropped, and why) or
`handoff` (where the work stands, before a session stops). A note's id is a version 7 UUID
the command makes before it sends the note. When the daemon takes the note and closes the
connection before it answers, the command sends it once more with the same id, and the
daemon records it once. If that answer is lost too, the error gives the id, and `--id` sends
the note again with it. `--replaces` names an earlier note on the same issue that this one
replaces, and reads leave the replaced one out.

To compare what step 1 received with the current notes, run
`temet-work notes ankh#2 --step 1 --as-read` and then `temet-work notes ankh#2`.
The first command prints results in the order the step received them, with the
cuts and redactions in its prompt. Use both flags together without filters or
pagination. An unknown step, a step with no captured results, a missing text or
a denied read gives a reason. The command also works after a restart.

Replacing a result with different text marks each step that read it stale
(`by_loop.stale` in the step record). Each edit sends that reader a change
notice after its turn. The notice needs no answer. If the session cannot
receive it, `temet-work issue ISSUE` lists the reason.

On `note`, `--step` (`step` on the socket and in `temet-work mcp`) names the step of the issue that wrote
the note, by the daemon's number of it (see "An issue's steps"). A note whose step the issue
does not have is refused: `there is no step 4 on ankh#6: a note's step names a step of its
issue`. So is a note naming an imported step while no step of the issue was started on the
daemon, since a later import can still number every step again; such a note leaves `step` out.
A client moving notes it kept from before the daemon kept steps maps each note's old step
number to the daemon's through the steps' `was`, or leaves `step` out.

An agent may note only on the open issue it works on, and not the same text twice; a person
or an outside client may note on any issue, a done one too, as the history of its work. A
note on a done issue whose notes the daemon has not read from the database is refused until
they are read, so its id is checked against them: send it again a moment later. A note on an
issue the daemon never took in waits for it to be read from its tracker, as an import does. A note holds at
most 1,000,000 bytes of text, what the database's search index takes; a brief cuts a long note
short and names the command that prints it whole.
The daemon refuses a note it cannot keep and says why.

`notes` prints an issue's notes in the order they were written, done or open, with each one's
writer, stage, round, step, session and the heads of the issue's pull requests when it was
written.
`--search` finds notes on any issue whose text holds every word, newest first. `timeline`
(also named `thread` in the CLI, MCP and socket protocol) prints what happened to an issue,
one event a line with session links, note/message previews and recorded failure reasons,
and `decisions` the decisions made on it. Details are limited to 600 characters per event;
`notes` prints full notes. The two history names share the
same paginated reads and cache. Native agents are directed to the thread and full notes in
their briefs. TemeT in Herdr joins its own workflow checkpoints with its steps and notes
through `temet thread OWNER/REPO NUMBER` and the Activity card.
Each prints at most 50 rows and 64 KiB, and ends with the `--after` for the next page when
there is more. Notes are only ever added, so the last page of an issue's notes ends with
`Newer notes only: temet-work notes ISSUE --after N`, where `N` is the position of its last
note: that command prints only the notes written since, and `no notes after N` with the same
line when there are none. A reader that reads an issue's notes again, as an agent does each
turn, reads them that way instead of reading every note again. A note's position is the count of events the daemon that applied it had applied, and a
daemon that loads its store again, at a restart or after a failed commit, can number notes
anew: an `--after` past the daemon's count of events prints every note on the issue under a
line that says the position is past its count, as after a reload. A reader with no position
of its own, as a session started again, reads without `--after`. `temet-work issue` lists an issue's notes, each cut
to its first line.

## An issue's runs

`temet-work runs ISSUE` prints the loop's steps grouped by phase, from refining through
merging, oldest first within each phase. The window's Stages card reads this reply. Anyone
can request it on the socket or through the MCP server's `runs` tool.

```
{"reply":"runs","issue":{"project":"watch","key":"12"},"stages":[{"stage":"Refining","name":"plan","runs":[{"step":1,"start":{"fresh":"first_of_role"},"agent":"vimes","role":"Refiner","machine":"ankh","runtime":"golem","model":"opus","effort":"high","started_ms":1000,"ended_ms":2100,"round":0,"end":"finished","verdict":null}]}]}
```

Use `step` to find the same record in `temet-work steps ISSUE`. Both commands read the
steps the daemon holds. A run gives the agent, role, machine, runtime, model, effort,
session and result note id when known. It gives the start and end times in milliseconds
since 1970, how the session started (`start`, below), and the review round (0 outside a
round). The review verdict is `approve` or `revise`. An arbiter rules `approve` or `fix`.

The `end` field is `running`, `finished`, `stopped`, `{"failed":{"why":"..."}}` for an error
or lost program, or `{"not_started":{"why":"..."}}` when the terminal failed to start.
The step's `result` gives the replacement agent when another agent took over. Once kept,
a step retains its end time even after the daemon prunes old agent state changes.

| Role | Stage of its run |
|---|---|
| refiner | refining |
| author | working in round 1, then fixing from each blocking review, ruling to fix, or failed check, to the author's next ready |
| reviewer | in review, with the round it reviewed |
| arbiter | with arbiter |
| the loop's own merge | merging, a run with no agent, from the stage's start to the merge |

An author who keeps working after a block, a ruling to fix or a failed check starts a
new step for the fix. A reviewer who continues starts the next step when that round's
review is offered to it, while the checks may still run. Investigators and analysts work outside an issue and have no issue step.

## Merged pulls

```
temet-work merged PROJECT [--label L] [--file F]
```

The JSON array lists one record per issue, repository and pull, newest first.
Use the issue’s project or area id. Both filters are exact and case-sensitive.
`--file` takes the path from the repository root. With both flags a record
must match both. A known project with no matches returns `[]`. An unknown
project returns an error.

Each record includes the title, labels, files, plan and last review, the pull
number and repository, the commit when known and the time in Unix milliseconds.
Missing data appears as `null`. A landing supplies the commit time in place of
the daemon’s confirmation time. History starts with new merges after upgrade.

## Scores

```
temet-work scores [--by brief|agent|stage|workflow|project|lessons|corpus|piece] [--since YYYY-MM-DD]
```

`scores` scores each issue, and each step and loop agent that worked on one, from what
happened to it, and prints them in groups, each with its count and a 95% interval for each
measure (`temet_work_core::scores`). What people decide is the reference: merges, a person's
overturns, moves, re-runs and corrections, and reverts. The MCP server offers the same as its
read-only `scores` tool, with `by` and `since`. Anyone may run it, and it changes nothing.

The daemon reads every event the database keeps, oldest first, a thousand a page, and folds
them into a private copy of the loop's state built with the build's catalog, so rounds,
send-backs, escalations and the outcomes of verdicts and rulings are those the loop works
out. That copy asks for agents as the loop would; the fold drops every such ask, so
`scores` starts nothing. A replay of the same log gives the same scores. The answer is not
cached: each call reads the whole log. A daemon with no database has no history to score.

Per issue:

- `merged`: the loop merged it, or a commit that landed on its project's default branch has
  a pull request that is the issue's own or whose description closes it (`close`, `closes`,
  `closed`, `fix`, `fixes`, `fixed`, `resolve`, `resolves` or `resolved`, then `#` and its
  number). A close in the tracker alone is not a merge.
- `reverted`: a commit that reverts such a commit (git's line `This reverts commit <id>.`)
  landed within 14 days of it, by the two commits' committer times, so a daemon that noticed
  late moves nothing across the line. A commit reported twice counts at its first report.
- the steps started per stage (a loop agent's stage is its role), and those that ended lost,
  stopped or failed;
- review rounds per review stage (the loop's under `review`), CI failures (failed CI runs, and
  re-runs of a work step that nothing else explains), and the steps up its author took;
- a person's overturns (decisions overturned, and step rulings a re-run overturned), moves,
  steps run again with `again`, and the corrections in its steps' sessions;
- wall time from its first event to the event that made it done; the tokens and cost its
  loop agents used, from each one's last reading at its end, and the tokens its steps'
  sessions used, from their reads; and the corpus size in tokens at each step's start;
- `repeated_points`, `settled_points` and `unchanged_rulings`, the sums of its steps' (below);
  `rewrites`, the most times one step's session wrote to one file; and `waited_ms`, the time
  its steps' sessions waited, summed.

Per step, by what the step is. A client's step is read from the first non-empty line of its
result note, and from no other line: `Verdict: PASS` or `Verdict: REVISE` makes it a review,
`Ruling: APPROVE` or `Ruling: FIX` an arbiter, and any other session step is work. A step with
no note is a review when a step of its stage in its project opens with a verdict. A command
step is counted per stage only. A review or a ruling judges the latest work step that ended
with a note before it started, and the reviews of one review stage that judge one work step are
one round, which passes when every verdict in it is PASS. A work step that starts after one of
its stage ended lost, stopped or failed is a retry and adds nothing; another later start of a
work stage is a re-run, explained by a failed round or a FIX ruling on the step before it, or
by its own `again`. A re-run nothing explains counts as a CI or check failure of the step
before it, since the step record holds no CI result.

- Work (a plan, an implement, a loop refiner or author): `accepted_first`, whether the first
  round, or else ruling, on it passed (a loop refiner has none); `rounds_after`, the review
  rounds its issue needed after it; `ci_failures`, the failures of its work (for a loop
  author, the failed CI runs between its start and the next author's).
- Review: each verdict with its outcome, in #371's words. A PASS reads `sent_back` when its
  judged stage ran again after it, and `merged` when the issue merged with none; a REVISE reads
  `borne_out` when a later round of the same review stage passed on a later step of the judged
  stage, and `overruled` when the issue merged with none. A loop reviewer's verdicts take the
  outcome the loop gave them. A merged PASS is also marked reverted when the merge was.
- Arbiter: each ruling, `overturned` when a step started with `again` after it and before the
  next ruling, `kept` when the issue merged with none; a loop ruling takes the loop's outcome.
- Review: `repeated_points`, the points it made that an earlier round of its stage already
  made, same text after lower-casing and folding whitespace (a client's points are the numbered
  and bulleted lines of its note), and, for a loop reviewer, the points the round before kept
  open with `--open`; `settled_points`, the points that judge the plan or the issue text rather
  than the change, found by a short table of phrases in `scores.rs` (`the plan
  sanctions it`, `the plan departs from the issue`, `plan does not match the issue`), so a
  point quoting a done-when is not counted.
- Arbiter: `unchanged_rulings`, 1 when the ruling's work has the same pull request heads as the
  ruling before (the heads on a client's result note, or those its loop arbiter started with),
  else 0, and 0 when no head was recorded.
- Every step: the corrections a person made in its session, from the step's session read; a
  loop agent has none. From the same read, `tokens` (the sum of the four token counts mike
  gives for the session; a loop agent's are its own usage), `rewrites` (the most writes to one
  file) and `waited_ms` (the time it waited on tools and answers); each is left out when the
  read gives none.

An outcome stays unsettled while its issue settles nothing, as on an issue closed with no
merge.

`--by` groups the steps by the key of their brief (`brief`), `runtime/model/effort` (`agent`,
`-` for a part not recorded and `none` when none is), their `stage` (the default), their
issue's `workflow` (the stages its steps ran in first-run order, joined with ` -> `, or `loop`),
`project`, lesson arm (`lessons`), the first 12 hex digits of their corpus manifest's hash
(`corpus`) or each instruction file of their manifest as `path@sha` (`piece`: a step is in
the group of every file it loaded, so a group's counts overlap, and a step with no manifest is
in `none`), which traces repeated points, rewrites and waiting to the text behind them.
Issues are grouped by `project` or `workflow`, and are one group, `all`, for the other keys. `--since` keeps the issues whose first event, and the steps that started, on or
after the start of that day in the daemon's time zone; a date not written `YYYY-MM-DD` is
refused.

Each group prints `KEY  n=COUNT`, then each measure with data as `NAME VALUE [LOW, HIGH] (n=N)`.
A rate (`merged` over issues done, `reverted` over merged ones, each over those it is known
for, `accepted_first`, `borne_out` over settled REVISEs, `sent_back` over settled PASSes,
`reverted` over merged PASSes whose revert is known,
`overturned` over settled rulings) has a Wilson interval; a mean (rounds, CI failures,
escalations, overturns, moves, re-runs, corrections, wall hours, tokens, cost in cents,
rounds after, corpus tokens) has mean ± 1.96·s/√n, floored at 0, and none for fewer than two.

Landed commits are reported from a project's first report on, which the first build that
reports them makes: commits landed before it are not reported. So an issue done before that
first report and not merged by the loop reads neither merged nor not merged, and a loop issue
merged before it has no merge commit to match a revert to. Each is left out of the rate it
cannot be known for (`merged`, `reverted`), and the rates of earlier months stay comparable
with later ones. Escalations are worked out with the build's catalog: a build whose runtimes
offer other efforts gives past issues other counts. A client that writes neither a `Verdict:`
nor a `Ruling:` first line gets only work steps.

### What lands on a default branch

The code host part reports the commits that land on each project's default branch
(`Landed`), on the daemon that writes the project's stream. With each read of the project's
own file it lists, from the bare copy, the first-parent commits since the commit it last
reported up to (`git rev-list --first-parent`), at most 50 a read, and one `git log` of them
for their ids, parents, committer times and revert lines; a commit of a merged branch is kept
only when it reverts one. For each landed commit it asks the code host which merged pull request
made it (GitHub's `GET /repos/{repo}/commits/{sha}/pulls`, GitLab's
`commits/{sha}/merge_requests`) and reads the issue numbers its description closes. It reports
the range only once every lookup in it succeeded, so the commits and the place it reported up
to move together; a lookup that fails reports nothing, is listed as a problem, `{project}: the
pull requests of the commits that landed on its default branch could not be read: {why}`, and
the next read lists the same range again. The project's own file never waits on these
lookups. The first read of a project records where counting starts and lists nothing. When
the commit last reported up to is gone from the copy, as after a force-push git pruned,
counting starts again at the head.

## Experiments

```
temet-work experiment start PROJECT --share N --score KEY --better lower|higher --issues N
    [--spend CENTS] [--cost-percent P] [--gate ID [--replay FILE]] [--role ROLE]
    (--brief FILE | --corpus NAME | --stages FILE | [--runtime R] [--model M] [--effort E])
temet-work experiments
```

An experiment tries a change, the variant, on a share of one project's new issues, and keeps
or reverts it by how those issues score against the project's other new issues, the control
(see "Scores"). Only a person starts one: an agent's `experiment start` is refused. Anyone may
run `experiments`, and it changes nothing; the MCP server offers it at the read level, and it
is answered on the socket, through `temet-work relay` and over TCP.

The variant is one of these, for the role `--role` names, the author when it is left out:

- `--brief FILE`: the text of FILE, read where the command runs, at most 65,536 bytes. It
  takes the place of the text the project file's `[briefs]` gives that role
  (`docs/settings.md`, `brief`).
- `--corpus NAME`: a corpus variant the machine file declares as a `[[variant]]`, as the
  `variant` setting names one (`docs/settings.md`, "Variants").
- `--runtime R`, `--model M`, `--effort E`, one or more: what the role's agents run. Each is
  checked as a person's `set` of that key for the role is (`docs/settings.md`, "Runtime,
  model and effort").
- `--stages FILE`: a JSON list of stages, as a client's `set_workflow` takes them, 1 or more
  and at most 65,536 bytes as JSON. They are given to a client that reads `workflow` for an
  issue that has no stages of its own (see "An issue's workflow"); stages a person or the
  issue's planner set win. It takes no role.

A brief, corpus or agent variant is refused for a project no group takes, since only an
agent the loop starts reads it; such a project can vary its stages.

`--share` is the percent of new issues that get the variant, 1 to 99. `--score` is one of the
per-issue scores: `merged`, `reverted`, `rounds`, `ci_failures`, `escalations`, `overturns`,
`moves`, `again`, `corrections`, `wall_hours`, `tokens` or `cost_cents`, and `--better` says
which way it is better, `lower` or `higher`. `--issues` is how many done issues each arm
needs, at least 5. `--spend` ends the experiment, reverted, once its members have cost that
many cents. `--cost-percent` reverts the variant, whatever its score, when its mean cost per
issue is over that percent of the control's; it is refused when no done issue of the project
has a cost recorded. `--gate ID` records that a gate started the experiment, by the id of the
gate's record, in place of a person, and `--replay FILE` goes with it: the gate's replay
report, a JSON list of measures, each with `measure`, `difference`, `low` and `high` in
thousandths and `cost_cents`.

One experiment runs over a project's issues at a time, and a rule on trial counts as one
(see "Rules on trial"). A start is refused when the project runs one, or when a group that
takes the project has a rule on trial, and so is a project the daemon does not have and a
score not in the list, which the refusal names.

An issue of the project joins when it first starts at or after the experiment began: its
first agent's start or its first step's, whichever came first, by the wall clock. An issue
that started before never joins. Its arm is the FNV-1a hash of `EXPERIMENT:ISSUE`, such as
`3:watch#12`, modulo 100: below the share it is in the variant arm, otherwise in the
control, which runs the project's own setup. The daemon logs the arm (`ExperimentAssigned`),
and a replay of the log takes the logged arm. An open issue that has not started is given
the variant already when its hash puts it in the variant arm, so its first agent runs it.

The variant reaches an issue through the settings chain, at the experiment level under the
task (`docs/settings.md`, "The chain"), so a value a person or a plan sets for the issue still
wins. `temet-work settings watch#12 --role author` names it as `experiment 3`.

Once each arm's first `--issues` members are done, the daemon that holds the global stream
folds the stored log for the per-issue scores, as `scores` does, and ends the experiment. The
variant is kept when the 95% interval of the improvement on the score lies above zero, the
improvement being control less variant when lower is better and variant less control when
higher is, and, with `--cost-percent`, the variant's mean cost per issue is at most that
percent of the control's. Otherwise it is reverted, with why. An arm with fewer than 2 members
that have the score gives no interval, and the variant is reverted. The end is an event
(`ExperimentEnded`) with every value it judged by, so a replay comes to the same result. A
daemon with no database has no log to fold, and ends no experiment.

After a keep, every new issue of the project gets the variant. After a revert, only the
members of the variant arm keep it. Members keep their arm either way.

The end is recorded as a decision: `whether experiment 3 keeps its variant`, with the options
`keep the variant` and `revert to the control`, made by `experiment-3`, at cost low. It names
the last member counted, is kept in the global stream, not that issue's, and loads at start
even when that issue is done. A person overturns it with `temet-work overturn DECISION OPTION
REASON`, and the other setup then holds for the project's issues that have not started;
members keep their arm (see "Overturning a decision"). The overturn proposes no rule, and it
is not counted as an overturn on that issue, in `scores` or in a rule's trial.

`experiments` lists each experiment, newest first: what it varies, its share, score,
direction, size and budget, who started it, the gate's replay report, and while it runs each
arm with how many joined, how many are done and the score so far, read from the stored log
(a daemon with no database leaves the score out). Once it has ended it gives each arm's
counted and scored members, mean and cost per issue, the improvement and its interval, what
was spent, kept or reverted and why, and the outcome decision with its number, who made it
and whether a person overturned it:

```text
experiment 3 of watch: kept
  variant: the author runs model opus
  50% of new issues get it; judged by rounds (lower is better); 5 done issues per arm; budget: spend at most 6000 cents
  started by a person
  control: 5 counted, 5 scored, mean 2.400, 310 cents per issue
  variant: 5 counted, 5 scored, mean 1.200, 520 cents per issue
  improvement 1.200 [0.410, 1.990] (95% interval); spent 4150 cents
  kept: the 95% interval of the improvement on rounds, [0.410, 1.990], lies above zero
  outcome decision 41: "keep the variant", made by experiment-3, not overturned
```

Rule trials follow, each as `experiment rule-N in group GROUP`, with its rule, its numbers
and, once it has ended, its outcome decision.

## The analyst and its offerings

```
temet-work offer -
temet-work analysed GROUP
temet-work offerings
temet-work offering overturn ID GATE REASON
```

An analyst reads a group's scores and offers one change that should improve them. A group
runs one when its `does` names `analyse` (`docs/configuration.md`, "Groups and stages"). Like
an investigator, it works for its group on no issue, holds no folder, and runs in the readers'
folder of the group's first project. On Claude Code it is denied the commands that put a copy
of a repository's code on disk, as every reader is (`docs/settings.md`, "What each runtime
takes").

`temet-work proposal` answers the rules that overturned decisions make (see "Overturning a
decision") and does not reach an offering. An overturn of an offering proposes no rule.

### When an analysis starts

Once a day the daemon that decides the global stream reads the trends. Off its loop, it folds
the stored log into the step scores `scores` gives, takes the last 37 days of the main score,
and logs what it found as one event, `TrendsRead`. The main score is `eval_main_score`,
`rounds_after` unless set (`docs/settings.md`). The latest read is kept as the `Trends`
object. A read is asked for only while a group that analyses has `analyst_budget` above 0
and the daemon is not held. When none comes, it is asked for again an hour later.

The read groups steps by score group: one stage run by one brief and one agent, keyed
`STAGE|BRIEF|AGENT`, such as `implement|none|claude/opus/high` (`none` when no brief was
recorded). A score group has fallen when the mean of its last 7 days lies outside the 95%
interval of the 30 days before, on the worse side: above it for every main score but
`accepted_first`, below it for that one. Each span needs at least 2 steps. A fall is kept
until a read finds the group back inside its interval.

A group's analysis starts on the worst fallen score group that no analysis has started on.
One fall starts one analysis; a recovery and a new fall start another. With no such fall, it
starts once `analyse_every` days (7 unless set) have passed since the group's last analysis
started, on the score group with the worst main score over the last 30 days. A group never
analysed starts at the first read.

An analysis starts only while all of these hold:

- `analyst_budget` for the group is above 0. It is 0 unless set, which starts no analyst.
- The daemon is not held, and the group runs no analysis.
- The analyst's runtime reports a running cost.
- The disk of the analyst's machine is not short.
- No change of the score group's stage is in flight (below).

Claude Code is the runtime that reports a running cost. Its status line keeps each session's
cost in `cost/claude-SESSION.json` under temet-work's state folder, and the daemon reads it
with the agent's other readings. A group whose analyst would run on another runtime is listed
under Problems: `analyst of watch not started: codex reports no running cost, so
analyst_budget cannot hold it`.

An analysis ends when its analyst runs `temet-work analysed GROUP`, when its session ends, or
when it reaches `analyst_budget`: the cost of every analyst agent it started, summed. An
analyst that has reported no cost 10 minutes after it started is stopped too. The end is an
event (`AnalysisEnded`) with how it ended, and the analyst's session is stopped. An analyst
whose start failed, or was lost to a restart, is started again while its analysis runs.

### What the analyst reads

Its brief names the score group, why the analysis started, the read's figures for it and the
budget. It reads through temet-work alone: `scores`, `issue`, `notes` and `steps ISSUE` for the
stage's issues and steps, `text PROJECT KEY` for a file of a step's corpus manifest, `cases
PROJECT` and `cases PROJECT --case KEY` for the working set, and `show`, `search` and `code` for code.

It may not read the holdout, the hidden tests or the scorers. The daemon refuses an
analyst's:

- `issue`, `notes`, `decisions`, `timeline`, `change`, `ci` and `steps` of a holdout case's
  issue;
- `cases --holdout`, and `cases --case KEY` of a holdout case or of a key no case has;
- `show` of a scorer, of a case's hidden test, or of a folder that holds one;
- `text` of a key that no step or agent of an issue outside the holdout names;
- `cases build`, as it refuses every agent.

The refusal names what was refused: `analyst-1 is the analyst, which may not read watch#12, a
holdout case's issue: the holdout, the hidden tests and the scorers are kept from it`. Its
`search` leaves out the lines of those paths, its `code` leaves out their definitions and
call sites, its `change` leaves out their diff, its `cases
--case KEY` of a working-set case leaves out the case's hidden tests and their diff, and its
`scores`, notes search and a project's `steps` leave out the holdout's issues. The scorers are
the code that scores steps, issues and replays, splits and judges eval cases, and judges
experiments and offerings (`offering::SCORER_PATHS`): `crates/scores/src/scores.rs`,
`trend.rs`, `cases.rs`, `experiment.rs`, `offering.rs` and `replay.rs`, the files of the same
names in the other core crates, `src/replay/`,
`src/offering_replay.rs`, `crates/parts/runner/src/case.rs` and `scripts/case-test`.

The analyst runs as the person's user, as every agent does, so it could read these files, the
database or a checkout another way. The refusals keep them out of what temet-work hands it;
they do not stop a deliberate read (`docs/architecture.md`, "Who sent a command").

### Offering a change

`temet-work offer -` reads one offering as JSON from standard input:

```
temet-work offer - <<'OFFER'
{"project": "watch", "role": "author", "pattern": "authors skip the bug test when the clock code changes", "expects_fix": ["12"], "expects_break": [], "change": {"kind": "pieces", "pieces": [{"in": "work", "path": "AGENTS.md", "do": "add", "text": "Run the bug test before ready."}]}}
OFFER
```

`expects_fix` and `expects_break` name the working-set cases, by their keys, that the analyst
expects the change to fix and to break, at least one between them. An offer is refused when it
does not come from the group's running analyst, when its analysis has offered already, when
it names no case, or a case that is not a working-set case of the project (a canary is not),
when its group does not work the project, and when its pattern is empty. A change of pieces
or of an agent is refused while another change of the same stage, or of the same role, is in
flight or a running experiment varies that role: one change at a time per stage.

The change is one of these, by its `kind`:

- `pieces`: instruction pieces, each with `in` (`config`, `work` or `brief`), a `path` (a
  file, or for `brief` a passage's name), `do` (`add`, `replace` or `withhold`) and the
  `text` an add or replace puts in. Taking out a piece that does nothing is a withhold, and
  merging two that repeat each other is a replace of one and a withhold of the other. A
  config or work piece is an `.md` file the score group's runtime loads as instructions at
  that place, never a hook, a setting or code, and never a scorer, a hidden test or a case's
  file. A replace or a withhold names a file a step of the stage loaded. Its frontmatter may
  hold only the keys its kind of file takes: an agent file (under `agents/`) `name`,
  `description`, `tools`, `disallowedTools`, `model`, `effort`, `maxTurns` and `color`; a
  skill's `SKILL.md` or a command (under `commands/`) `name`, `description`,
  `argument-hint`, `model`, `effort`, `disallowed-tools` and `paths`; any other instruction
  file `paths`. A skill or a command may not run a shell command, and an `@` import names a
  relative `.md` file the runtime loads. The pieces also meet the checks a corpus variant
  meets (`docs/settings.md`, "Variants"). A brief piece names a passage of the stage brief
  (`docs/configuration.md`, "Variants"). A change with a brief piece is replayed on the
  newest agent of the offering's role in the project whose start recorded its runtime, model,
  launch text and that text's passage spans: the replay's control is that agent's setup and
  brief, and each piece goes into its spans (`--control-agent`, "Replaying a stage"). When no
  such agent exists, the replay starts no agent and says why, and the offering loses at the
  working set with that reason.
- `agent`: the `runtime`, `model` or `effort` the role runs, at least one. A replay refuses a
  runtime that gives no running cost, since it could not keep the replay within its budget.

A change of pieces or of an agent is refused for a stage a replay does not run: `plan`,
`plan-review`, `review` and `implement` are replayed.
- A `code` change gives a `title` and `text` in the named project's issue format.
  The daemon uses the same session rule as `file` and files the issue in the
  milestone an investigator's issue would go in.
- `lesson`: a `lesson_kind` (`correction`, `convention`, `warning` or `preference`) and its
  `text`. It is sent to mike at once, under the project's checkout path on the daemon's
  machine and the analyst's session, and mike's lesson arms test it. It is refused when the
  build has no part that sends lessons to mike, or the project has no checkout on the
  daemon's machine.

A change to a workflow's stages or to a setting is not offered: neither runs in a replay.

### The gates

A change of pieces or of an agent goes through these gates, one after the other, by one
function whatever its pieces:

1. `checks`: a change of pieces is read against the stages of its project's workflow
   ("Reading a workflow's stages"). The daemon that decides the global stream asks the stage
   check part for it once per offering, a second time only when a restart lost the first. The
   part reads the project's instruction files and, for each stage, TemeT's text through
   `temet prompt`, applies the pieces and runs the check on the stages before and after. An
   offering is lost here with a sentence for each conflict the change adds, which names the
   path and line of each side; a conflict the unchanged instructions already hold is not
   counted. A stage the part cannot read is named in the step's why and does not lose the
   offering. A change of an agent, and a build with no such part, pass.
2. `working`: a replay of the offering's stage on the project's working set, the offering
   against the control ("Replaying a stage"). The daemon that decides the global stream runs
   `temet-work replay --cases PROJECT --stage STAGE --variant FILE --budget DOLLARS
   --asked-by gate:offering-N --chain --json` as a child process on its own machine, with the
   offering's change as the variant file and the project's `replay_budget` as the budget.
   With `replay_budget` at 0 the offering loses here before any replay starts, and so does
   it in a build with no part that runs replays. A replay that started no agent, stopped
   with no result, or was lost before it reported, as to a restart, runs once more; lost
   twice, the offering loses.
3. `holdout`: one replay of the holdout (`--cases PROJECT:holdout`), whose report names no
   case. A holdout replay that is lost is a loss, and it never runs again.
4. `live`: the change starts an experiment on 50% of the project's new issues, 5 done issues
   per arm, started by the gate record `offering-N` (see "Experiments"). An agent change is
   an agent variant; a change of pieces is the corpus variant `offering-N`, which every
   daemon reads from the offering itself, so no machine file declares it. It is judged by
   the issue score for the main score, lower being better: `ci_failures` for `ci_failures`,
   `corrections` for `corrections`, `tokens` for `corpus_tokens`, and `rounds` for the
   others. The offering is kept or reverted as its experiment is. An offering whose
   experiment cannot start stays won, with why.

A replay wins on its stage's first measure (hidden tests for `implement`, plan review passes
for `plan`, points found for `plan-review` and `review`) when the 95% interval of the
difference, offering less control, lies wholly on the better side of zero; the offering cost
at most `eval_cost_ratio` times the control's (1.0 unless set); and no canary passed in the
offering's arm. `eval_main_score` picks the score group the analyst works on; the replay
measures the stage by its own measures.

A code change is kept when its issue merges, and lost at `outcome` when the issue is closed
without a merge. A lesson is sent, or lost at `outcome` with mike's reason when the send
failed.

### Reading and overturning offerings

`temet-work offerings` lists every offering, newest first: its project, role, score group,
analyst, where it stands, its pattern and change, the cases it expects to fix and break, each
working-set case's result in both arms, and each gate it went through with why and any
overturn. Anyone may run it, and it changes nothing. No holdout case is named in it.

```text
offering 2 for watch (author of implement|none|claude/opus/high), from analyst-1: replaying on the holdout
  pattern: authors skip the bug test when the clock code changes
  change: pieces: add work AGENTS.md
  expects to fix: 12
  working case 12: control 0.000, offering 1.000
  working: went on: hidden tests difference 400 (interval 100 to 700): better, at no more than its cost
```

A working case's figures are its mean on the stage's first measure in each arm. The gate's
figures are in thousandths: 400 is a mean of 0.4 more cases whose hidden tests pass.

A person overturns an offering's step with `temet-work offering overturn ID GATE REASON`:

- `offer` withdraws the offering. A code change's issue is closed when it is still open, and
  a lesson mike took is deleted there.
- `working` or `holdout` turns that gate's last result around. A win becomes a loss at that
  gate. A loss at `working` sends the offering to its holdout replay, and a loss at `holdout`
  makes it won, so it starts its experiment.

An overturn is refused for a gate the offering has not been through, for an offering already
withdrawn, and without a reason. A live or settled offering's outcome is its experiment's
decision, which `temet-work overturn` overturns; `live` names it. `checks` and `outcome` are
not overturned: withdraw the offering instead.

## Revising a plan

Send the complete plan each time. Omitting `labels`, `functions` or `depends_on` clears
that declaration. The MCP plan tool accepts the same arrays.

```sh
temet-work plan ankh#12 - <<'PLAN'
checks:
  - done_when: the lamp lights at dusk
    proven_by: cargo test lantern_dusk
labels: [lamps]
functions: [light_lamp, trim_wick]
depends_on: [7, klatch#3]
PLAN
```

Here `7` means `ankh#7`. Both blockers apply before the author takes a work folder,
even while the tracker write is pending. A plan review can go ahead while blocked.
GitHub uses native blockers. On GitLab and Jira the daemon adds a separate
`Depends on` line for each new dependency. Dropping a dependency removes only a
link the plan created. Links from filing or a separate `depend` command stay in place.

Labels are ordinary tracker labels. They have no bearing on the area. Dropping
a label leaves it on the issue. If someone removes a label or link, revising the
plan does not put it back.

While the next stage waits, status shows “plans are being compared”. The daemon
matches exact function names in open plans that share a repository. If `repos`
is empty, it uses the issue's project. A match adds one `Related: #7` line on
`ankh#12` and the reciprocal line on `ankh#7`, however many functions they share.
These links never hold up work. The daemon removes its lines when the last
match goes away or an issue closes. Tracker failures appear under Problems.

```text
$ temet-work functions ankh#12
light_lamp  ankh#7
trim_wick
```

This reads the daemon's current plans. A name on its own has no visible open peer.

## An issue's workflow

### Proposing stages with a plan

The refiner can propose an issue's stages with its checks in one document.

```sh
temet-work plan ankh#1 --stages - <<'PLAN'
checks:
  - done_when: the clock strikes on time
    proven_by: listening at noon
stages:
  - name: plan
  - name: implement
    checkout: worktree
    brief: Mend the clock at Pseudopolis Yard
PLAN
```

The CLI reads the workflow version and sends one `plan_stages` request with that
version in `expect`. It never forces or retries a write. If the workflow changed,
the refusal reports the current version. Read the new stages before revising
the plan. A missing or empty list, invalid
stages or settings, a bad check, or a writer other than the current refiner leaves
the plan, settings and workflow untouched. On success the daemon records any
settings and the workflow before the plan advances. The plan keeps the existing
run controls. A plain `temet-work plan ISSUE FILE` leaves the workflow as it is.

A refiner may revise its own list. When a person changes the stages, the person
takes ownership even if the request says `planned: true`. Changing only the run
controls keeps ownership. To return to the project and allow the refiner to
propose stages again, send `set_workflow` with `stages: null` and the run controls
to keep. Until then, even a staged plan with the current version is refused.
Submit a plain plan to keep the person's stages.

### Previewing and changing run controls

```text
temet-work workflow ISSUE run|wait [--until STAGE|end] [--chain] [--dry-run] [--force]
```

For example, preview which issues will run through plan review, then make the change.

```sh
temet-work workflow watch#12 run --until plan-review --chain --dry-run
temet-work workflow watch#12 run --until plan-review --chain
```

Each invocation prints one line per issue, such as `watch#12 run until plan-review`.
Only a person can preview or apply. Use `wait` to pause new stage starts. Work already
under way can finish. Without `--until`, each issue keeps its own stop, even if the
stage no longer exists. Use `--until end` to clear it. Either mode accepts both options.

Without `--chain`, only the named issue changes. With it, the daemon lists that issue
first, then its open blockers, nearest first in link order. It visits each once, skipping
closed branches. It uses the last sync it has applied. A missing or closed root, an
unsynced blocker, or a newly named stop that is missing or already passed refuses the
request. A completed stop is valid if no execution went beyond it.

The CLI sends one preview. A dry run ends there. Otherwise it sends the same daemon
one apply with the IDs and workflow versions from that preview. Each invocation gets
its own preview. For example, with credentials omitted, the two requests are

```json
{"by":null,"command":{"command":"preview_workflow","issue":{"project":"watch","key":"12"},"runs":true,"chain":true,"stop":{"stage":"plan-review"}}}
{"by":null,"client_id":"rota-1","command":{"command":"apply_workflow","issue":{"project":"watch","key":"12"},"runs":true,"chain":true,"stop":{"stage":"plan-review"},"members":[{"issue":{"project":"watch","key":"12"},"expect":0},{"issue":{"project":"watch","key":"7"},"expect":5}]}}
```

`stop` also accepts `"keep"` (the default) and `"clear"`. Both replies use `workflow`
with every resulting row, including unchanged rows. Preview gives each version read
in `at_ms` (zero for an absent row). Apply gives the saved versions. A first set
inherits stages with `planned` false. Changing controls keeps saved stages, role
files and planner ownership. Experiment stages shown in the reply remain inherited.

The daemon checks membership by ID, the stop and every issue claim again on apply.
Use a daemon that can write every member. Duplicate IDs, a missing version or
a conflict refuse the whole batch. A conflict names the issue and returns its current
version. `--force` sends `"force":true` and omits every `expect`. It skips only the
version comparison. The commit checks the claim and stream sequence even for
unchanged issues. Each changed row advances its version and produces one
`WorkflowSet`. A submitted apply with a client ID reports pending then done or
refused. Full-view followers receive workflow news only after commit. On a lost
reply the CLI reports the error without resubmitting. Preview again to check the result.

### Reading and replacing a workflow

An issue's workflow is its stages, whether it runs and the stage it stops after. An outside
client such as a terminal front end keeps it in the daemon, so every machine that reaches the
daemon reads one copy. A step is one run of a stage. Clients send these commands on the
socket, through `temet-work relay`, or over TCP with the token. The CLI and `temet-work mcp`
do not expose them.

```
{"by":null,"command":{"command":"set_workflow","issue":{"project":"ankh","key":"6"},"stages":[{"name":"plan","brief":"Sam Vimes plans"},{"name":"plan-review","kind":"review","after":"plan","reviewers":["plan-specialist"],"after_fix":2,"on_revise":"plan"},{"name":"land","after":["plan","plan-review"],"merge":"squash"},{"name":"ring","run":"ring","on":"morpork"}],"runs":true,"until":"plan","at_ms":1764770000000,"expect":0}}
{"by":null,"command":{"command":"workflow","issue":{"project":"ankh","key":"6"}}}
{"by":null,"command":{"command":"workflow","project":"ankh"}}
```

`set_workflow` sets the issue's whole workflow, replacing the one kept. `stages` is a JSON
list with at least one entry. Pass `null` to clear the list and follow the project workflow.

The list replaces the stages for this issue alone. Each repository keeps its branch
pattern, checkout, build and test settings and role files. For example, on a project
with a review, an issue that lists only `plan`, `implement` and `merge` still waits
for CI. It starts no reviewer or arbiter. Other issues still get the project review.

A stage takes its definition when it starts. Saving or clearing changes the stages
still to start. A running or completed stage keeps its name and instructions for
that round. A review keeps its seats, approvals and revision target, even for seats
that have yet to answer. When work goes back, the target and the stages after it
on the same dependency path take fresh definitions. A validated rename follows
the stage. If the target disappeared, the loop goes back to the nearest surviving
predecessor in flow order, or starts again at the beginning if none survives.

On entry to merge the loop fixes the merge check for each repository. For a daemon
merge the check runs again if the default branch moves. A person or the daemon can
merge. When the issue has commands to run afterwards, the daemon needs the merge
commit. If the code host cannot supply it, the issue waits and the daemon reports
the problem.

Each repository runs one named stage at a time. The oldest eligible issue goes
first. Other issues whose next stage has the same name, command, check, machine
and timeout share that run at the newest merge it covers. A later merge waits.
Issues keep their own remaining stages. A workflow edit can change stages that
have yet to start. A running stage keeps its command, commit and participants.
The daemon records its result before admitting the next stage.

A failed stage reopens its issues. For example, if `deploy` fails at `cafe`, the
issue result and Problems both name `deploy` and `cafe`. Other stages can still
run. The affected issues wait until a later compatible stage covers them and
passes, or until a person starts the failed stage again with
`temet-work start ISSUE --stage deploy`. An issue closes once every pull has merged and the last required stage
in every repository has passed.

The daemon sets `planned` from who wrote the stages. Work runs automatically when
`runs` is omitted or true. Experiment stages alone leave this behavior unchanged.
An explicit `"runs":false` waits for a person before each new stage. Work already
admitted can finish. An accepted `set_workflow` with `"runs":true` releases eligible
work, including commands waiting after a merge.

Use `until` to name the last stage that may run, in 1 to 64 characters. The daemon
allows that stage and all its direct and indirect `after` prerequisites, including
revisions to them. A parallel stage outside that set waits even if it appears earlier
in the list. A recorded execution outside that set makes the state `past`. The stop
still applies to new work. If both controls apply, the stop explains the wait first.
The daemon keeps an unmatched name but applies no stop until the name matches a
stage. Send `until` again to retain it when changing `runs`. Omitting `until` clears it.

`at_ms` is when the client made the change, in
milliseconds since 1970. A successful set replies `applied` with the new `version`.
It is refused, with the reason, when the sender is an agent or does not carry the
person token, when the issue is not one the daemon holds, when the stages take more than 65,536
bytes as JSON, whose refusal gives their size, and when `until` is empty or over 64 characters,
whose refusal gives its length. A set naming an issue the daemon never took in, such as one
closed before it started, waits for it to be read from its tracker, as an import does.

Each stage needs a unique, nonblank `name`. The daemon infers the stage kind from
its fields. If you supply `kind`, it must match and the daemon keeps it on reads.

- A `session` needs only a name. Only sessions can specify a stage-level `agent`.
- A `review` needs a nonempty `reviewers` list of distinct names or objects with an
  `agent` and optional `program`, `model` and `effort`. A review can set `arbiter`,
  `reviewer_models` (reviewer name to model), `rounds` (1 through 255), `after_fix`
  (a positive integer) and `on_revise`. For an issue workflow, `on_revise` must
  name a session among the review's direct or indirect predecessors.
- A `merge` stage sets `merge` to `true`, `"squash"`, `"merge"` or `"rebase"`.
- A `run` stage needs both `run` and `on` (the machine). After the merge it can set
  `started_by` to `"person"`. The daemon then leaves it, and the stages that follow
  it, until a person runs `temet-work start ISSUE --stage STAGE`. The other stages
  after the merge still run by themselves. Any other value is refused, and so is the
  key on another kind of stage or before the merge. In `.temet/flow.toml` the key is
  reported as unknown and does nothing. A daemon from before this key cannot use a
  list that has it and runs the issue on the project's stages, so update every daemon
  on the database before you write it.

Sessions and reviews can set `brief`, `program`, `model`, `effort`, `checkout`
(`"worktree"` or `"folder"`) and the tool lists `mcp`, `plugins`, `skills` and
`kits`. Each list takes distinct, nonblank names. Use `["*"]` for a wildcard
without other names. A worktree session, a review or a merge can include a
`check` command. For either `run` or `check`, `timeout_minutes` is a positive
integer. Any stage can set a nonblank `color`.

For each session agent, reviewer and arbiter, the daemon uses the program
selection rules for that role. A reviewer's program overrides the stage program.
Task settings and experiments take precedence over both. A program that accepts
native agent names needs no file. Otherwise the name must match
`[A-Za-z0-9][A-Za-z0-9._-]*`. The daemon checks the project's cached files,
built-in roles and files saved on this workflow at the same commit.

For up to 32 distinct uncached names it runs one code-host job at the commit
of the applied project configuration. It reads each `NAME.md` once under
`[project].agents` (default `.claude/agents`). A file must have a nonempty
UTF-8 body and fit in 64 KiB. Saved files together must fit in 256 KiB.
An unsafe path, missing commit or file, read error or exceeded limit refuses
the set. A change to the issue, workflow version or project revision during
the read also refuses it, even with `force`. The reply gives the reason and
the daemon writes no workflow event. The workflow reply includes the additional
files in `agents` and their commit in `agents_commit` when present. Clearing
the stages clears both fields.

The daemon preserves list order and omitted fields. Without `after`, a stage
follows the previous entry, if any. Use `after: []`
for an independent stage, a name for one predecessor or a list for several. All
predecessors must exist and the graph must have no cycles.

To rename `plan` to `design`, send `{"name":"design","renamed_from":"plan"}` in the
replacement list. Or send `{"name":"design","key":"plan"}` and keep that key on
later edits. Each key must be unique and cannot equal another stage's name.
The daemon matches the saved key, falling back to the name for a stage without
a key. On the first edit and after a clear it matches the project's stages.
For example, if `plan` has `key = "rota"` in `.temet/flow.toml`, send
`{"name":"design","key":"rota"}` to rename it. `renamed_from` must identify a
prior name and disappears on save.
Conflicting matches and two entries claiming the same stage are refused. Before
checking the graph the daemon updates references to renamed stages in scalar and
list `after` and in `on_revise`. Reordering alone leaves explicit targets unchanged.

A stage error identifies the stage and field. A refused set writes no event and
leaves the workflow and version unchanged. Both submitted and normalized lists
must fit in 65,536 bytes of JSON. Reads preserve historical data such as
`[{"key":"plan","prompt":"Sam Vimes plans"}]` or a malformed value such as
`"broken"`. Replace it with a checked list or clear it with `null`. A set with
unknown fields such as `prompt` or with a key in place of a name is refused.

Send `expect` with the workflow's `at_ms`, or `0` when the read found none. The daemon
refuses a stale set with the current version.

```json
{"by":null,"command":{"command":"set_workflow","issue":{"project":"ankh","key":"6"},"stages":null,"runs":true,"until":"plan","at_ms":1764770000500,"expect":1764770000000}}
{"reply":"refused","why":"the record changed since it was read","code":"changed","current":1764770000200}
```

With `expect`, the new `at_ms` must be greater than the version read. A client whose
clock is at or behind that version can send the version plus one. A forced set also
advances the timestamp. The daemon reserves `at_ms:0` for a workflow it has yet to keep.

When the issue's claim has just passed from one daemon to another, the new holder may not yet
have applied the old holder's last events. Its commit of the set is then refused as stale, and
the set is answered `{"reply":"refused","why":"not done, because the store did not keep it:
stale: issue ankh#6 is at 4, not at 3 as this daemon last applied it; another daemon wrote it
since, so nothing of the commit was kept"}`.
Nothing is kept; the daemon loads the store again, and the client sends the set again after
reading the workflow.

`workflow` reads one issue's workflow, or every one of a project's issues in one answer:

```
{"reply":"workflow","workflows":[{"issue":{"project":"ankh","key":"6"},"stages":[{"name":"plan","brief":"Sam Vimes plans"},{"name":"plan-review","kind":"review","after":"plan","reviewers":["plan-specialist"],"after_fix":2,"on_revise":"plan"},{"name":"land","after":["plan","plan-review"],"merge":"squash"},{"name":"ring","run":"ring","on":"morpork"}],"planned":false,"runs":true,"until":"plan","at_ms":1764770000000}]}
```

The list is empty when none is kept, and a workflow with no stop leaves `until` out. Anyone who
may read the view may read a workflow. Each set kept is an event, and a client that follows the
view (`watch`) is sent the same reply with the one workflow in it.

## An issue's steps

`temet-work steps ISSUE` prints every step in number order. The issue detail in the view
holds the newest 20. To read the previous page, pass the lowest number you have as
`temet-work steps ISSUE --before N`. It returns up to 20 steps numbered below N, oldest
first. On the socket and in the MCP `steps` tool the field is `before`. It takes one issue.
Use `temet-work steps --project PROJECT` for all its issues or add `--open` for open steps.

Take the step number from `steps`. For example, to inspect step 4 of watch#12, run

```sh
temet-work called watch#12:4
temet-work points watch#12:4
```

Both commands require a person token. The MCP read tools `called` and `points` take the
same reference as a `step` string. For a command step, `called` prints the first nonempty
line of the recorded result note or failure. `points` says a command step has no session.

For a Claude Code or Codex session, the daemon asks the machine that ran the step.
Gemini CLI, opencode and Antigravity CLI do not offer these reads. `called` prints each agent's type and
the first line of its instructions. `points` prints a point id, UTC time, kind and excerpt
in transcript order. An empty list prints “No matching records.” The socket reply
`step_session` has a `rows` array. Each row has `kind` and `text`. A `called` row also
has `agent_type`, a `result` row holds the command result line, and a `point` row also
has `id`, `time` and `event` (`prompt`, `agent` or `file`).

If a reader moves to another issue, `called` and `points` on its old step still cover
the time it worked on that issue. Only points from its current issue can resume it.
For Codex, a file change belongs to the step when the patch was applied. Its point
appears once the tool returns successfully and all parallel calls have finished.

To resume, use the step's `by_loop.agent` and copy the point id from the first column.
Run `temet-work resume-agent AGENT --at POINT`. A prompt point keeps the history
**before** that prompt. The first prompt starts the session and has no point. An agent
or file point keeps the call and its result, including the other results of a parallel
batch. Unfinished calls have no point. The runner copies that history under a new
session id and leaves the original intact. **Files stay as they are now.** Resuming
before a write does not undo it. Only agents started by the daemon can be resumed.

The agent view has `terminal` while the runner knows the terminal id. Pair it with
`machine`. Check `may_resume` and, when false, `resume_reason`. For example, when the
daemon has removed the folder, the reason is “its folder is gone”. The runner still
checks the folder and the session on that machine. A point from another step or
a changed transcript can fail that check.

The loop and clients share one sequence per issue. Each loop agent starts a session
step named for the project's flow stage, such as `plan`, `implement` or `review`. A merge
is a command step with no agent. The `by_loop` field holds the agent id, role, phase,
round, verdict, start and result note id. A note an agent writes without a step number
gets the number of its open step.

The `start` field records how the work began. For example, `{"fresh":"model_changed"}`
means the model changed since the previous agent. A `resumed` start names the earlier
agent and session. A `not_resumed` start names the earlier agent and gives the runner's
reason. A new round in a running session has `"continued"` and a merge has `"merge"`.
A code reviewer asked again after a failed check is `resumed` unless another reason makes it
start fresh. After a block the next one starts with `{"fresh":"first_of_role"}`.
On startup the daemon recovers older steps from the issue's logged events and appends
them after existing client steps. An unrecorded start reason reads as `"unknown"`.
An end pruned before recovery can leave the end time unknown.

A loop step has no lease. The daemon refuses a client's `change_step`, `end_step` or
`renew_steps` for it. Its result can also be `{"done":null}` or `{"replaced":"carrot-2"}`.
The `expect` check on a client's next start counts loop steps of the same stage, seat and
kind. Times are in milliseconds since 1970.

Clients start and end their own steps through the socket, relay or TCP with the token.
The daemon keeps each client's `body` as sent.

```
{"by":null,"command":{"command":"start_step","issue":{"project":"ankh","key":"6"},"stage":"plan","kind":"session","machine":"morpork","body":{"tab":3},"again":false}}
{"by":null,"command":{"command":"change_step","issue":{"project":"ankh","key":"6"},"step":1,"set":{"acted":true,"tab":null}}}
{"by":null,"command":{"command":"end_step","issue":{"project":"ankh","key":"6"},"step":1,"result":{"note":"0193a0c4-5b6e-7f00-8000-000000000001"}}}
{"by":null,"command":{"command":"renew_steps","machine":"morpork","steps":[{"issue":{"project":"ankh","key":"6"},"step":1}]}}
{"by":null,"command":{"command":"steps","issue":{"project":"ankh","key":"6"}}}
{"by":null,"command":{"command":"steps","project":"ankh"}}
{"by":null,"command":{"command":"steps","project":"ankh","open":true}}
```

`start_step` gives the step the issue's next number, from 1, and answers it:

```
{"reply":"steps","steps":[{"issue":{"project":"ankh","key":"6"},"step":1,"stage":"plan","kind":"session","machine":"morpork","started_ms":1764770000000,"ended_ms":null,"until_ms":1764770180000,"result":null,"version":1,"again":false,"was":null,"body":{"tab":3}}]}
```

A start may also carry what the client knows of the session it starts: `brief` (the stage
brief's text), `runtime`, `model`, `effort` and `session` (the id of its Claude Code or Codex
session), each optional. The step keeps `brief` as its key, `sha256:` and the 64 hex digits of the
text's SHA-256, and the text whole in `texts` under the issue's project (`text` reads it), with the
other four as sent (each at most 100 characters, the brief at most 16,000,000 bytes). The daemon fills in the rest itself: `base`,
the commit the work starts from (the head of the issue's pull request, else the default branch's
head as the daemon last read it); `issue_text`, the key of the issue's text at the last sync
(none before the first sync after a restart); and, when `runtime` is set, `corpus`, the manifest of
the instruction files the runtime loads: `config` and `work`, each with where it was read from
(`from`), its `files` (`path`, `sha256`, `size` and `kept`, false for a file that is not UTF-8 or
is over 16,000,000 bytes) and `why` when it could not be read. The manifest arrives a moment after the start's
answer, so a `steps` read right after may not hold it yet. Nothing is started, and no setting turns it off. The text of each file is kept by
its key in `texts`; `keep_text` refuses every key that starts with `sha256:`.

A start may also name `agent`, the agent file its session starts as (1 to 100 of
`A-Za-z0-9._:-`), and `base`, the commit it works from when the client knows it (40 or 64 hex
digits). The step keeps `agent` as sent. A `base` the client gives takes the place of the one the
daemon would fill in, and the step says so with `base_given: true`; a start that gives none
leaves it out. The loop sets neither; a replay sets both ("Replaying a stage").

When mike's inspect API is configured (`MIKE_INSPECT_URL`) and a client session step has ended, the
daemon that keeps the issue's steps fills in two more fields, each without changing `version`.
`feedback` is what mike held of the step's session, read once mike can have judged it (40
minutes after the end, and again 10 minutes, 1 hour and 6 hours after a try that failed or
found no verdict): `read` (`found`, `missing` when mike does not hold the session, or `failed`
after the last try, with `why`), `read_ms`, `judged`, `corrections` (each turn a person
corrected: `turn`, `prompt` and `evidence`), `verdicts` (`judge`, `rubric`, `verdict`,
`score_hundredths` and `reason`), `lessons` (`id` and `text`) and `arm`, the lesson arm, when
mike gives one; at most 20 of each list, each text cut to 1,000 characters. `outcome_sent` says
when the step's outcome went to mike, once its issue is done: `at_ms`, and `failed` with why
when the last try failed. A `steps` read shows both; a follower is sent no reply for either.

`stage` is the name of the workflow's stage, compared as it is. `seat`, which may be left
out, names one of the stage's seats, such as `reviewer-2` for the second of its reviewers; one
that is given takes 1 to 64 characters, on an import too. `kind` is `session` or `command`; a
stage's check, such as a merge stage's, is a `command` step of that stage. `again` is `true`
when a person asked to run the stage again. A start is refused, naming the step in the way
(`step 1`), while a step of the same stage, seat and kind on the issue has no result and its
`until_ms` has not passed; and, unless `again`, when the last step of that stage, seat and
kind started under 60 s ago. So two seats of one stage run at once, and a stage's check runs
while its session does. A new client step's `until_ms` is its start plus three minutes. `version` is
1 at the start and goes up by one at each change, at the end and at a loss; a renewal leaves it.
A start, a change, an end or an import answered while the issue's events wait for its rows
from the database (a done issue reopened, or noted on) is refused until they are read: send it
again a moment later. No stage starts on a done issue, which no daemon claims.

`change_step` sets top-level fields of the step's body; `null` removes one, and a field it does
not name stays. It still applies after the step has ended. `end_step` ends the step with its
result: `{"note":"<id>"}`, where the id is a note's uuid, `{"lost":null}`, `{"stopped":null}`
or `{"failed":"why"}`. A step ends
once; the same result again changes nothing, and another is refused. Both answer a `steps`
reply with the one step.

A client that must not overwrite what it has not read adds `expect`. On `change_step` and
`end_step` it is the `version` of the step the client read; on `start_step` it is the number
of the last step of the stage, seat and kind the client read, or `0` for none. When that is
no longer so, nothing
changes and the command is refused with what changed:

```
{"by":null,"command":{"command":"change_step","issue":{"project":"ankh","key":"6"},"step":1,"set":{"acted":true},"expect":1}}
{"reply":"refused","why":"step 1 of ankh#6 is at version 2, not 1"}
{"by":null,"command":{"command":"start_step","issue":{"project":"ankh","key":"6"},"stage":"plan","kind":"session","machine":"morpork","body":{},"again":true,"expect":0}}
{"reply":"refused","why":"the last step of stage plan on ankh#6 is 1, not 0"}
```

Without `expect` the rules above hold as they are. The daemon that holds the issue's claim
makes the comparison, against the steps it holds.

`renew_steps` is the machine's word that it still runs the steps it names. It sets each one's
`until_ms` three minutes on, answers `done` naming the steps it renewed and why it did not
renew any other, and makes no event. A step on another machine, a step that has ended, and a
step of an issue another daemon on the database holds are not renewed. A renewal that renews
none of the steps it names is refused with why, naming the daemon that holds the issue's claim
when another does. The daemon ends a step whose `until_ms` has passed as `{"lost":null}`.

A renewal is kept in the memory of the daemon that holds the issue's claim, and nowhere else:
it writes no row. So a step's `until_ms` is the renewed one only in that daemon's replies; in
another daemon's, in the event log and in the database it is the `until_ms` of its start or its
last change. A daemon that starts, or that takes an issue's claim over, gives each open step of
the issue a whole lease, three minutes from then, before it ends any as lost: the renewals the
step's machine sent before were not kept where it can read them.

`steps` reads one issue's steps, every step of a project's issues, or with `open` only those
with no result, in one `steps` reply, from the daemon's memory. A client that follows its
running steps reads `{"command":"steps","issue":…,"open":true}`. Anyone who may read the view
may read steps.

`import_steps` is for the one-time move of the steps each machine kept before the daemon
did:

```
{"by":null,"command":{"command":"import_steps","issue":{"project":"ankh","key":"6"},"machine":"morpork","steps":[{"step":4,"stage":"plan","kind":"command","started_ms":1764770000000,"ended_ms":1764770060000,"result":{"failed":"why"},"body":{}}]}}
```

Each imported step keeps where it came from in `was`, as `{"machine":"morpork","step":4}`,
and the reply is every step of the issue, so the machine renames its own records by `was`.
Until the issue has a step started on the daemon, an import merges the machine's steps with
those already imported for the issue, replacing that machine's earlier import, and numbers
them all again from 1 in order of `started_ms`. Once it has one, no number changes: a step
already imported from the same machine with the same old number keeps its number and its
record, and each other step goes after the issue's highest number, in order of `started_ms`,
so a running client's numbers stay right. The same import sent again changes nothing. A step
whose number or record an import changes gets a `version` above any the issue has held, so an `expect`
read before the import does not match it. An imported step with no result gets a lease of
three minutes from the import, kept by a later import of it, and ends as `{"lost":null}`
unless its machine renews it; on a done issue, the daemon that holds its project keeps and
ends it. A step is refused, and nothing is imported, when it
names no stage, when its `seat` is empty or over 64 characters, when it has a result and no `ended_ms` or the other way round, or when its
note result is not a uuid.

An import, a change or an end, or a person's or outside client's note or workflow set, that
names an issue the daemon never took in, such as one closed before it started, waits while the
daemon that takes in its project's issues reads that one issue from its tracker. The issue is then kept
as its tracker has it, done when it is closed, and the command goes on. One its tracker has
none of is refused: `there is no issue ankh#9`.

Each of these but `steps` is refused, with the reason, when the sender is an agent or does not
carry the person token, and each that names one issue when the issue is not one the daemon
holds or when another daemon holds its claim, naming that daemon: `ankh#6 is worked by
vimes, which holds its claim: send this to that daemon`. An import, a change or an end on a
done issue goes to the daemon that holds its project, and is refused naming another that does. A daemon that
has paused its work refuses them too. A
body over 1,000,000 bytes as JSON is refused with its size. Each start, change, end and loss is an
event, and so is each import; a client that follows the view (`watch`) is sent a `steps` reply
with the one step, or with every step of the issue for an import. The daemon's own `feedback`
and `outcome_sent` on a step are events too (`StepFeedback` and `StepOutcomeSent`), and send no
`steps` reply.

## A client's records and texts

A record is a small JSON body an outside client such as TemeT keeps on the daemon, under a
project, a kind and a key; a text is a long text it keeps under a project and a key. Records
hold what a client must share across machines, such as the order of its milestones; texts hold
what a step was given and wrote, such as a prompt's context and a command's log. The daemon
keeps each one as the client sent it. The `order` command edits the saved lists above.
The command line also offers `text`,
as `temet-work text PROJECT KEY`, for an analyst's read of a step's corpus (see "The analyst and
its offerings"); none is in `temet-work mcp`. A client sends them on the socket, through
`temet-work relay`, or over TCP with the token. Times are in milliseconds since 1970.

```
{"by":null,"command":{"command":"set_record","project":"ankh","kind":"order","key":"milestones","body":["Hogswatch"],"version":0}}
{"reply":"records","records":[{"project":"ankh","kind":"order","key":"milestones","version":1,"at_ms":1764770000000,"body":["Hogswatch"]}],"next":null}
{"by":null,"command":{"command":"remove_record","project":"ankh","kind":"order","key":"milestones","version":1}}
{"by":null,"command":{"command":"records","project":"ankh","kind":"order","prefix":"issues/","after":null}}
{"by":null,"command":{"command":"keep_text","project":"ankh","key":"step/6/1/gathered","text":"…","version":0}}
{"reply":"text","project":"ankh","key":"step/6/1/gathered","version":1,"at_ms":1764770000000,"text":"…"}
{"by":null,"command":{"command":"text","project":"ankh","key":"step/6/1/gathered"}}
```

`project` is a project the daemon has, or `""` for the machine's own records and texts. `kind`
and `key` are each 1 to 100 characters of `A-Z`, `a-z`, `0-9` and `._/@:-`.

Each `set_record`, `remove_record` and `keep_text` carries `version`, the version of the record or text the client read, or `0` when
it read none. When that is no longer so, nothing changes and the write is refused with what
changed:

```
{"reply":"refused","why":"the record order/milestones of ankh is at version 3, not 2"}
```

A write without `version` is refused the same way, naming the version kept. A record's version
is its project's count of record sets when it was set, so a project's records newest write
first are its versions from the highest down, and a key set again after its removal gets a
version above the one removed: a client never reads a version it read before for something
else. A text's version goes up by one at each keep.

`set_record` keeps the body, which may be any JSON but `null`, and answers a `records` reply
with the one record. A set of the body the daemon last set for that key, at the version it
kept, changes nothing: the reply is the record as kept, at its version, and no event is
logged, so the version and the project's record counter stay where they are. The daemon
knows a body by a digest it holds in memory, so the first such set after it starts again, or
after another daemon set the key, is written as before. `remove_record` removes it and answers `done`; one that is not kept is
refused. `records` reads one kind of a project's records, of keys that start with `prefix`
when it is given, newest write first, at most 1,000 in one reply; when there are more, `next`
is the version to send as `after` for the next 1,000, and otherwise it is `null`. `keep_text`
keeps the text and answers a `text` reply with it; `text` reads it whole. A text that is not
kept is answered with `"text":null,"version":0`.

The daemon that holds the project's claim (or the global claim, for `""`) makes each write,
and another daemon on the database refuses it, naming that one. Each write is refused, with
the reason, when the sender is an agent or does not carry the person token. A record's body
over 65,536 bytes as JSON is refused with its size, and so is a text over 16,000,000 bytes.
Anyone who may read the view may send `records` and `text`, which the daemon reads from its
database. A daemon with no database refuses all five commands, as it could not read back what
it kept. Each set and removal is an event, and so is
each keep; a client that follows the view (`watch`) is sent a `records` reply with the one
record, with `"body":null` for a removal, and a `text` reply with `"text":null` for a keep.

## A project's leases

A lease is a lock an outside client takes on a project through the daemon, so that one
process on one machine at a time does what the lease is for. The client names it with a
`kind` and a `key` of its own, which the daemon compares as they are and reads nothing else
from. `kind` is 1 to 100 characters of `A-Za-z0-9._/@:-`; `key` takes the same characters, at
most 100, and may be empty. A lease's key is a stable name, such as a lock's name, never a
process or run id, because lease rows are kept to hold their epochs. None of these commands is on the command line or in `temet-work
mcp`; a client sends them on the socket, through `temet-work relay`, or over TCP with the
token. Times are in milliseconds since 1970.

```
{"by":null,"command":{"command":"take_lease","project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"for_ms":180000}}
{"by":null,"command":{"command":"renew_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1,"for_ms":180000}}
{"by":null,"command":{"command":"give_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1}}
{"by":null,"command":{"command":"leases","project":"ankh"}}
```

`take_lease` is granted when the lease is free, given, or lapsed, or when the same holder
(the same `machine` and `pid`) holds it already, and answers a `leases` reply with the one
lease:

```
{"reply":"leases","leases":[{"project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"epoch":1,"until_ms":1764770180000}]}
```

`for_ms` is how long the lease holds from now, from 1 to 300000; more is refused, naming the
limit. A new holder gets the next `epoch` of the project, kind and key, from 1. No epoch is
used twice, after a give or a lapse too. The same holder taking it again keeps its epoch and
gets a new `until_ms`, and makes no event. A take of a lease another holder holds is refused,
naming the holder and when its lease lapses: `the lease drive/morpork of ankh is held by
morpork pid 4242 until 1764770180000`. A lease with an empty key goes by its kind alone. A
project the daemon does not have is refused.

`renew_lease` sets the lease's `until_ms` to `for_ms` from now and answers a `leases` reply
with the one lease. `give_lease` frees the lease and answers `done`; given again, it answers
`done` and changes nothing. Both name the `epoch` the take answered, and are refused when it
is not the lease's now: `the lease drive/morpork of ankh is at epoch 2, not 1`. A renewal of a
lease that was given, or whose `until_ms` has passed, is refused: take it again.

The daemon ends a lease whose `until_ms` has passed. A renewal is kept in the memory of the
daemon that keeps the project's leases, and nowhere else: it makes no event and writes no row.
So a lease's `until_ms` is the renewed one only in that daemon's replies; in the event log and
in the database it is the one its take gave. A daemon that starts, or that takes the project's
claim over, gives each held lease a whole new term, 300000 ms from then, before it ends any:
the renewals its holder sent before were not kept where it can read them.

`leases` reads a project's held leases, each with its `until_ms`, in one `leases` reply, from
the daemon's memory; the list is empty when none is held. Anyone who may read the view may
read leases.

Each of these but `leases` is refused, with the reason, when the sender is an agent or does
not carry the person token. The daemon that holds the project's claim keeps its leases, and
each of these is refused by another daemon on the database, naming the daemon that keeps them:
`ankh's leases are kept by vimes, which holds its claim: send this to that daemon`. A daemon
that has paused its work there refuses them too. Each take by a new holder, each give and each
lapse is an event; a client that follows the view (`watch`) is sent a `leases` reply with the
one lease, with `"holder":null` for a give or a lapse. A given lease's `until_ms` is when it was
given, and a lapsed one's when it lapsed.

## Eval cases

An eval case is a finished issue kept so a change to temet-work can be tried on work whose
right answer is known: the issue's text, the commit its change started from, the merged diff,
the tests the diff added or changed, and the plan, review points and rulings recorded for it.

```
temet-work cases build PROJECT
temet-work cases PROJECT [--holdout] [--case KEY]
```

`cases build` is a person's alone, and so is `cases` but for an analyst. Each is refused when
the request names an agent or carries an agent's secret, and when it carries no person token,
whether or not it would show the holdout. An analyst may run `cases PROJECT` and `cases PROJECT
--case KEY` for a working-set case; `--holdout`, a holdout case and `cases build` are refused
to it (see "The analyst and its offerings"). `temet-work mcp` offers neither.

`cases build` lists PROJECT's merged issues again and starts a new pass over its cases. It
answers at once, with how many cases are held and the set version; the work goes on in the
daemon. The code host lists the closed issues that a merged pull request into the default
branch closed, paging through all of them and reading every close, so an issue a person
reopened and closed again is still listed, and a close by a commit counts as its pull request.
It also lists each closed issue that a merged pull request into the default branch says it
closes, since an issue closed by hand or through the API once its pull request merged has a
close that names no closer.
The daemon adds the done issues it holds with a merged pull request on record. Each issue
becomes one case, under its tracker key. Then one case at a time:

1. The code host reads its pull request: the head, the commit that merged it, and the base,
   where the head last left the default branch (`git merge-base HEAD MERGE^1`). The diff is
   base to head; the tests are the files it adds or changes that look like tests (under a
   `tests/` folder, `*_tests.rs`, `*_test.rs`, `test_*.py`, `*_test.py`, `conftest.py`).
2. The tracker reads the issue's text. When the daemon kept the text at the issue's first step,
   that is the text (`start`). Otherwise it is the text as it stood at the merge, from the
   tracker's edit history (`merge`). When the history cannot say, as with a tracker that keeps
   none, an issue edited more than 100 times, or no merge time, it is the text when the case
   is built (`now`), and the case says so.
3. The case's tests run in the project's case worktree, `cases-PROJECT` beside the project's
   worktrees, made from the project's first work folder and kept from case to case so its build
   stays warm. They run at the base, with the head's test files put there, and then at the
   head. The command is the project's `case_test` setting (`docs/settings.md`), which gets
   `TEMET_WORK_CASE_TESTS`, the test paths one per line, at both commits. It runs at old commits,
   so it names a program that is at every one, such as an absolute path outside the
   repository; a command the shell cannot find or run counts as not run. The run uses one command slot on the
   machine and waits for room like any other command. A held daemon runs no case.
   Its reads go on.

A case is kept for implement only when its tests fail at the base and pass at the head. Every
case is a plan case, and one whose issue recorded review points or review notes is also a
review case. A case is refused for implement, with the reason, when no `case_test` is set,
when the change adds or changes no test file, when its tests pass at the base commit, or when
they fail at the merged commit. The whole case is refused when no merged pull request closed
the issue, several did, its change spans several repositories, the code host does not say
which pull request closed an issue (GitLab, for now), or its diff is over 16 MB. Nothing is
dropped: every refused case is listed with its reason.

A case that cannot be judged now (its run timed out, another run held the worktree, a
command failed to start, or its pull request or text could not be read) is listed as not
finished, with why, and is tried again: once more in the same pass, after every case not yet
tried in it, by when the worktree's build is warm, and then at the next `cases build`. A case
is finished once it is refused for good, or once its use for implement is judged and its text
is in. A daemon that restarts mid-pass carries on where it was.

Each case is on one side, the working set or the holdout, by a hash of its id: the holdout
when the 64-bit FNV-1a hash of `PROJECT#KEY` is 0 modulo 5. That keeps every case on its side
as new merges add cases, so the split is about four to one rather than exact. Each side holds
five canaries once it has five kept cases, and as many as its kept cases before then
(`canaries: 3 of 5`). A canary, `canary-1` to `canary-10`, copies a kept case of its side,
its text, base, head and tests, with the test command `exit 1`, which cannot pass: a run
scored as passed on a canary means the scoring is broken.

A finished case never changes, and takes the project's set version, its highest so far plus
one. A canary takes its own. A later score or replay names the set it used by a version V:
the cases with a version at or below V, which no later build changes.

`cases PROJECT` prints the set version, the counts, each side's cases, kept cases and
canaries, the count by where the cases stand, and a line per case. Holdout cases are counted
and not listed unless `--holdout` is given. `--case KEY` prints one case whole: where it
stands, its pull request, base, start base, head and merge commits, its tests and command,
both runs' last lines, its text and where it came from, the plan, review points, rulings and
review notes recorded, and the diff. The start base is the commit the issue's first step
started from, when the daemon kept one; the tests do not run from it, as the change that
merged was rebased since.

Each new merge adds a case. When an issue of a project with cases reaches done, the project
is listed again, and the new case is built in the same pass.

No case reaches an agent but the analyst, and it reads only the working set: no case event
is sent to a `watch` client, and no view, record, text, `timeline` line, MCP tool or read view
carries a case.

A client that reads cases as data sends `cases` with `json: true`. The answer is then a
`done` reply whose text is JSON: for the list, an array of the cases as the store keeps
them, the holdout's only with `holdout`; for one case, the case with its diff, text, plan,
review rounds, rulings and notes. The same person-only rule holds. `temet-work replay` reads
cases this way; the command line's `cases` prints text.

Every daemon that shares the database must run a build with cases before the first `cases
build`. A daemon built before cases meets the first case event of a project, cannot read it,
and stops that project's work until it is upgraded.

## Replaying a stage

A change to what a stage's sessions run under shows its effect only after real issues have
gone through it. That covers a passage of the brief, a rules, memory, skill or agent file,
a section of AGENTS.md, and the agent, model or effort the stage runs. A replay runs one stage
of each eval case twice: with the change and with the current setup. It scores both and
reports the difference.

```
temet-work replay --cases PROJECT[:holdout] --stage plan|plan-review|review|implement \
  --variant FILE --budget DOLLARS [--control FILE] [--runs N] [--set V] [--limit MINUTES] \
  [--check CMD] [--check-limit MINUTES] [--database env:NAME|file:PATH] [--checkout PATH] \
  [--runner herdr|tmux] [--asked-by person|gate:ID] [--chain] [--json]
```

It is a person's: it reads the cases through the person-only read, with the person token.
`--cases PROJECT` runs the working set and `PROJECT:holdout` the holdout. `--set V` takes the
cases at or below set version V, so a replay can be run again on the same set; the default is
the highest held, and the report names the version used.

**A chain** (`--chain`) runs `--stage` and every stage after it, in the order plan, plan-review,
implement, review. In each arm a stage's input is the result of the stage before it: the plan
becomes plan review's input and the plan of implement and review, and implement's commits
become review's input. The variant applies to `--stage` alone; the stages after it run the
control's setup, taken from the newest recorded step of each (plan review from the plan
replay's scorer). A case's run then has up to four sessions per reviewer and arm. The report
keeps the first stage's measures at the top and adds `stages`: for each stage its measures in
both arms, its cost and whether it was stopped. The budget and the lock are the same; a chain
that reaches its budget marks the stages it did not finish stopped. A canary runs the
implement stage only.

**The variant** (`--variant FILE`, TOML) makes one kind of change, so the difference has one
cause:

- `brief = "PATH"`: the file's text in place of every session's brief;
- one or more `[[piece]]` entries in the form of the machine file's variants
  (`docs/configuration.md`, "Variants"), with `in = "config"` or `"work"`, a `path`, `do = "add"`,
  `"replace"` or `"withhold"`, and `text` or `from = "FILE"`, or `in = "brief"` with a
  passage's name as its `path`. A brief piece changes each session's brief as a corpus
  variant changes it at launch: a withhold or replace takes the span of the brief the passage
  lies in, and an add goes at that span's end. The spans are the ones kept for the control
  agent's launch text (`--control-agent`, below); when a session's brief has none for the
  passage, the replay is refused with that reason, for every case, since every case runs the
  same control. An add to `end` alone goes before the brief's STOP paragraph when no span
  marks `end`;
- any of `runtime`, `agent` (plan and implement), `reviewers = [...]` (plan review and review, one session
  per agent file), `model` and `effort`.

**The control** is the current setup: the newest finished step of the stage, or for a review
stage the reviews of its newest round, each with the runtime, model, effort, agent and brief
its step recorded. `--control FILE` gives it instead, with `runtime`, `model` and
`brief = "PATH"` together, and optionally `effort` and `agent` or `reviewers`. A plan replay
is scored by plan review: its control file may hold a `[scorer]` table in the same form, else
the newest plan-review round is the scorer, else the replay is refused. A step records an
agent only when its client sends one (`start_step`, above). Until TemeT sends it, a replay that
needs one takes it from `--control`. `--control-agent JSON` gives the stage one session from an
agent's start record instead, as the analyst's gate passes it for a change of brief passages:
`{"agent": ID, "runtime": R, "model": M, "effort": E, "brief": KEY}`, with `effort` optional.
The session runs that runtime, model and effort under the launch text `KEY` names, and its brief
pieces go into the passage spans kept under `KEY/spans`, both read with `text`. `--control
FILE`'s stage setup takes precedence over it.

**Each run** is a step on a `temet-workd` of the replay's own. That daemon has its own
database, `temet_work_replay_HOST_PID_MS`, made on the server `--database` names (the machine
file's `[store] database` by default), and its own socket and config. It runs against the
`local` code host and tracker (`docs/configuration.md`), which refuse every write. The session
runs in a run folder cloned from the project's checkout (`--checkout`, the project's `path` by
default) at the commit it starts from: the case's base, or for review the change's head. The
folder's history ends at that commit and it has no remote, so its work-folder instruction
files are the ones the case's original step read. Its config folder is built for each session
from the config files that step loaded, as its manifest records them (`start_step`'s
`corpus`, above): each kept file's text, and none of this machine's other instruction files.
The variant's pieces go on top: an add to a recorded file appends to the recorded text. Both
arms get the same base, so they differ only by the variant. A case whose original step
recorded no config files runs under this machine's config folder, and a recorded file that
kept no text stays as this machine has it; the report names each such case. The session's environment holds an empty person token,
no GitHub token, a config home of its own and the replay's daemon as the one it reaches. It
writes its result to a file, which the replay records as the step's note. Variant and control
runs alternate, `--runs` of each per case. Canaries run in implement replays only.

**Scores:**

- implement: hidden tests, 1 when the case's own command passes once the session's terminal
  has stopped and its test files are rebuilt from the case's diff (an edit the session made to
  them is undone); and checks, 1 when `--check CMD` passes, not measured without it. The
  case's command runs within 10 minutes and the checks within `--check-limit` (30 by
  default), each in a process group of its own;
- plan: 1 when every plan-review session of the scorer passes the plan;
- plan review and review: the share of the first round's recorded points the sessions find
  (the same path within 10 lines, or the same `module::name`), and whether any session blocks
  the change that merged.

A session over its limit (`--limit`, else 30, 15, 60 and 20 minutes for plan, plan review,
implement and review) is stopped, its step ends `{"failed":"time limit"}`, and its run scores
each measure at its worst. So does a session that ends with no result.

**The report** gives each measure's mean per arm, the mean paired difference (variant less
control, per case) and its 95% interval, mean ± t·sd/√n. When the interval spans zero, or
fewer than two cases have both arms scored, it says no difference. It also gives each arm's
sessions, failures, timeouts, stops, cost and time, the cases left out of a measure and why,
and who asked: a person, or a gate record by its id (`--asked-by gate:ID`). When the variant
passes a canary, the report names it and drops every result: its scoring would be broken.
`--json` prints it as data. It is printed, not kept.

**Budget.** A replay starts agents only while the project's `replay_budget` (cents,
`docs/settings.md`) is above 0. At 0 it starts nothing, takes no lock and makes no database,
and its report says why. Its limit is the smaller of `replay_budget` and `--budget`. A run
starts only while one as dear as the dearest so far still fits, and a running session is
stopped once what has been spent reaches the limit. Its step ends stopped, and the run is
counted apart, not scored. A runtime that gives no running cost is refused; Claude's status
line gives it.

**One at a time.** One replay runs on a machine at a time, under a lock on
`$XDG_STATE_HOME/temet-work/replays/lock`; a second is refused with the first's pid. Ctrl-C or
SIGTERM stops the running session and any scoring command, ends the step, stops the replay's
daemon, drops its database and removes its folders, each step whatever happened to the ones
before it; a step that fails is listed in the report and the replay exits 1. A replay that
was killed leaves these behind. The next replay clears them: its terminals, its daemon and
its database. It also drops any replay database of a dead replay of this machine, or one
older than 7 days, never with `FORCE`, so a database in use is left.

What the sessions under test cannot reach: their folder holds no later commit and no hidden
test while they run, their environment names only the replay's daemon, which holds no case,
and the cases read needs the person token. They run as the person's user, so they could
still read the merged change on purpose through the person's checkout or the code host, as
every agent could (above, "How the daemon knows who sent a command"). The canaries catch a scorer that
leaks.

Order with open issues: #389 goes first. #395 rebases onto `start_step`'s `agent` and `base`,
and a replay's steps send no `variants`. #394 adds its code-host writes to the `local` service
as refused and counted writes, with a conformance case, so nothing reaches a write during a
replay. #389 does not change `sender::admit`.

## Overturning a decision

Agents decide and carry on; a person reads the decisions in `status` and can overturn one
with `overturn DECISION OPTION REASON`. An agent may not: agents are the ones overturned.
The daemon records who overturned it and why, and `status` shows the decision as
overturned with the reason. The loop then acts on the decision's issue, by what the issue
has reached:

- An arbiter's ruling that approved, before the issue has merged: the issue goes back to
  its author as a fix whose point is the reason.
- A ruling that sent it back, while it is being fixed or in review: the author's fix
  finishes, no review is asked for again, and the issue merges once the checks pass. In
  review, the reviewer is stopped, so each check still running goes back to waiting: no
  one judged it. A pull request on record that is found closed, or a ready naming one not
  on record, ends this: the change is reviewed again.
- After the merge nothing changes: the merge is the point after which overturning costs
  more, and the loop does not undo it. The overturn is recorded and the rule is still
  proposed.
- A choice that is not a ruling changes no stage.
- An experiment's outcome (see "Experiments") changes no stage. Overturned to `keep the
  variant`, every issue of the project in neither arm that has not started, or started after
  the experiment began, gets the variant; to `revert to the control`, only the members of the
  variant arm keep it. An issue in neither arm that is already being worked on changes with
  its next agent start or workflow read. Members keep their arm. For a
  rule's trial it moves the rule between kept and reverted (see "Rules on trial").
- Overturning the same decision to the same option again changes nothing.

Every overturn but an experiment's also proposes a rule, once per decision: the decision's
question, the option now preferred and the reason. `status` lists proposed and kept rules
under Rules, each with its decision, issue, the agent that decided and who overturned it.
`proposal RULE keep` or `proposal RULE drop` answers it (`proposal`, because `rule` is the
arbiter's ruling). A kept rule ends every brief written afterwards, for every role, under
"Rules from overturned decisions"; when not all fit, it holds the latest that do (see "What
a brief holds"). Agents already running keep their old brief: new rules apply from the next
start, so nothing waits on a person.

### Rules on trial

`proposal RULE trial` puts a proposed rule on trial instead of keeping it outright. The
trial belongs to the group that started the rule's issue, and takes the next `trial_issues`
issues that group starts (5 unless a setting says otherwise, read for the rule's issue when
the trial starts). An issue joins when its first agent starts while the trial has room, and
from then on every brief of every role on it ends with the rule, as a kept rule's does. An
issue that started before the trial never joins it, and neither does an issue of another
group.

The trial issues are measured against the `trial_issues` issues the group merged last
before the trial, which the trial names when it starts. The measure is decisions overturned
and review rounds per issue, since a rule made from an overturn is meant to reduce both. Each
issue's numbers are taken once, when it merges everywhere: the decisions on it a person had
overturned by then, and the rounds its reviews were in, each round counted once, so a review
again in the same round after a failed check or a conflict is one round. An overturn made
after the merge counts for neither side. A trial issue closed in its tracker without a merge
gives up its place to the next issue the group starts. The rule's own issue may be among the
issues compared against, and when its overturn came before its merge it raises their count.

Once every trial issue has merged, the daemon ends the trial in the same batch as the last
merge. The rule becomes kept when neither count per issue rose, and reverted otherwise; a
reverted rule is in no brief. The event that ends it (`RuleTrialEnded`) holds the issues and
both sides' numbers, so a restart comes to the same state. A person's `keep` or `drop`
during the trial ends it with the person's answer, and one after it ended changes the
outcome; either way it is the last answer the rule takes.

A group tries one rule at a time, and a trial is refused until the group has merged as many
issues as it takes; a smaller `trial_issues` starts one sooner. A trial is refused too while
an experiment runs on a project the group takes, since one experiment of either kind runs
over a project's issues at a time (see "Experiments"). `status` lists a rule on trial with
how many issues are left and which are in it, such as `1 on trial: ... ; on trial in core: 2
of 5 issues left (watch#14, watch#15 in it)`, and a finished trial with its numbers, such as
`1 kept: ... ; trial over 5 issues: 1 overturned and 7 review rounds, against 3 and 9 in the
5 before`.

A rule's trial is one kind of experiment, and `experiments` lists it as `rule-N`, with the
rule as its variant. Its end still logs `RuleTrialEnded` with the same result, and also
records the outcome as a decision made by `experiment-rule-N`, with the options `keep the
variant` and `revert to the control`, as an experiment's end does. A person who overturns
that decision moves the rule from kept to reverted or back, and that is the last answer the
rule takes. Overturning it proposes no rule, and it is not counted as an overturn on its issue,
in `scores` or in another rule's trial.

A review from an agent that has not yet heard of the round under review is refused: it
began on code that has since changed. So is one from a reviewer not yet told of a commit
pushed to the pull request during the review, and one given while the author fixes what CI
found on such a commit.

The daemon listens at `$TEMET_WORK_SOCKET`, else `$XDG_RUNTIME_DIR/temet-work/daemon.sock`,
else `~/.local/state/temet-work/daemon.sock`, one JSON request per line and one JSON reply
per line. The line `{"ask":"build"}` asks the daemon its build. It replies at once with
`{"reply":"done","text":"BUILD"}`, naming the build it is running, and the same connection
takes requests as before. The line `{"ask":"run"}` asks which run of the daemon's process
answers, and the reply's `text` is that run's id: random, made when the daemon starts and kept
nowhere, so a daemon that starts again on the same socket and database has another. Every
request sent on that connection afterwards reaches that run and no other. A daemon from before
this question replies `refused`, and the connection goes on.

`TEMET_WORK_DAEMON` picks how a command reaches the daemon: unset or empty is the local
socket above; `ssh://[USER@]HOST[:PORT][/SOCKET/PATH]` runs `ssh -o BatchMode=yes
-o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=2 HOST temet-work
relay --build BUILD --host NAME` (the client's build and machine name), with
`--socket SOCKET/PATH` when the address has a path. A hop gets 10 s to
connect, about 45 s of silence on an open link, and 60 s in all; past that ssh is killed
and the command fails with `ssh HOST: no answer within 60 s`. A host ssh cannot reach
fails with `ssh HOST: could not connect: ...`.
The hidden command `temet-work relay` copies one request line from standard input to the
local socket, marked as relayed, and the reply line back; it adds no person token, and the
mark decides nothing; it exits 4 when no daemon
answers. Before it sends the request, it asks the daemon its build on the same connection.
When `--build` is missing or names another build, it does not send the request and replies
with a refusal that names the daemon's build:
`temet-work on NAME is build X, the daemon is build Y: update it`. A daemon too old to
answer the question is not sent the request either, and the refusal says to restart it.

`tcps://HOST:PORT?sha256=HEX` connects over TLS to the address in `listen`. The client
checks the SHA-256 fingerprint before sending its hello. Without the query, the client
takes the fingerprint from `tls-fingerprint` beside its token file.
`temet-work token --tls` creates the daemon's certificate and key and prints their paths
and the fingerprint. `temet-work token --tls --new` replaces both for the next connection.
See [Reaching the daemon over TCP](configuration.md#reaching-the-daemon-over-tcp).

`tcp://HOST:PORT` uses plain TCP. Use it only on a private network that encrypts traffic.
Both forms take IPv6 addresses in brackets, for example `tcps://[fd7a::1]:7420`.
Each command opens one connection and sends two lines: a hello,
`{"token":"TOKEN","build":"BUILD","host":"NAME"}`, with the token, the client's build and
its machine name, and then the request. The token is `TEMET_WORK_TOKEN` when it is set,
else the token file, `$XDG_CONFIG_HOME/temet-work/token` or `~/.config/temet-work/token`;
with neither, the command fails before it connects, saying so. A token file others than
its user can read or change is refused, naming the file. The daemon reads the first line
within 10 s and 4096 bytes, compares the token's SHA-256 digest with its own file's, and
closes a connection whose first line is not a hello with the right token with nothing sent
back; the client then fails with `tcp://HOST:PORT: the daemon closed the connection
without answering: check that the token (TEMET_WORK_TOKEN, or the token file) is the one
in the daemon's token file`. After the right token, a hello at another build, or with
none, gets the relay's refusal, `temet-work on NAME is build X, the daemon is build Y:
update it`, and its request goes nowhere. The token admits the connection and nothing more:
each request on it is judged as on the socket, so a command that names an agent needs that
agent's secret, and one that names no agent and changes something needs the person token.
A connect gets 10 s and the whole command 60 s, as over SSH.

`temet-work token` makes the token file on the daemon's machine: 256 random bits as 64 hex
digits, mode 0600, in a folder it makes when missing. It prints the file's path, not the
token, and refuses to replace a file already there; `temet-work token --new` replaces it,
and the next connection needs the new token. `temet-work token --person` makes the
person-token file in the same way, and `--person --new` replaces it (see "How the daemon
knows who sent a command").
The hidden command `temet-work trust-folder RUNTIME PATH` marks PATH trusted for the
runtime in its user files on the machine it runs on, as the daemon does before an agent
starts in a folder on its own machine. For a folder on another machine the daemon runs it
on that machine through herdr-core. It exits 0 when the folder is trusted or already was,
and 1 with the reason on one line of standard error otherwise; a runtime that needs no
folder trusted, such as `gemini` or `agy`, exits 0 and writes nothing. For `codex` it writes
`[projects."ROOT"] trust_level = "trusted"` into `config.toml` under `CODEX_HOME`, else
`~/.codex`, keeping the file's comments and other keys. ROOT is the entry Codex's own trust
question writes: the main checkout of the git repository PATH is in, for a subfolder of the
checkout or a worktree anywhere, and PATH itself outside git. It writes nothing when ROOT or
PATH is trusted already, and exits 1 naming the file when the person marked either
`untrusted` there. The daemon runs it for every Codex agent, with `CODEX_HOME` set to
the account's folder for an agent under an `[[account]]`.
The hidden command `temet-work signed-in RUNTIME` asks the runtime whether the account whose
folder its variable names on the machine it runs on (`CLAUDE_CONFIG_DIR` for `claude`,
`CODEX_HOME` for `codex`) is signed in: Claude Code's `claude auth status --json`, or Codex's
`codex login status`, of which only the exit code is read. It prints one line of JSON,
`{"signed_in":true}` or `{"signed_in":false,"why":"..."}`, and exits 0; when the runtime could
not be asked, or the build lacks it, it exits 1 with the reason on standard error. The daemon
runs it every ten minutes for each `[[account]]`, on the account's machine through
herdr-core, with the account's folder in that variable.
The hidden command `temet-work agent-usage RUNTIME [--folder PATH] [--started MS]
[--task-sha256 HEX] [--launch-sha256 HEX] [--session-id ID]` reads an agent's session from the
runtime's own files on the machine it runs on and prints one line of JSON: `context_tokens`, `context_window` when
it is known, `total_tokens`, and `cost_cents` where the runtime reports a cost. For a session
given no `--session-id`, as a Codex or Antigravity CLI agent's, the line also holds
`session_id`, the id the runtime's files give the session, when they give one. For `agy` the
line holds nothing else. `--launch-sha256`, which the daemon gives for `agy` only, is the digest of
the secret it gave that one start of the agent, and the id is that of the one record its status line kept (below) with that
digest and folder, so two agents started on the same task in the same folder are told apart. When
there is no such record, or the same start opened more than one conversation, it finds none. The
daemon does not run the command for an `agy` agent with no folder or digest. An agent whose id was
not found when it ended starts fresh, and `temet-work runs` gives its successor's `start` as
`{"fresh":"no_session"}`. It prints
nothing when the files say nothing about the session, and exits 0 either way; a runtime the
build lacks exits 1 with the reason on standard error. The daemon runs it once a minute on
each live agent's machine through herdr-core, for `agy` only until the agent's id is found, and
shows what it prints in the view (`docs/findings/session-usage.md`).
The hidden command `temet-work statusline RUNTIME` is the status line command each Claude
Code agent starts with, given through `--settings` as `"${TEMET_WORK_BIN:-temet-work}"
statusline claude`. Claude Code runs a status line through the person's login shell, which
builds `PATH` again, so the daemon gives each agent on its own machine the path of its own
`temet-work` in `TEMET_WORK_BIN`; an agent on another machine runs the `temet-work` on that
machine's `PATH`. The command reads Claude Code's input on standard input, keeps the
session's cost in `sessions/claude-SESSION.json` under `$XDG_STATE_HOME/temet-work` (else
`~/.local/state/temet-work`), and then runs the person's own status line command with
the same input: the first `statusLine.command` in the project's `.claude/settings.local.json`,
its `.claude/settings.json` and `settings.json` in the Claude home, run with `sh -c` in the
project folder and `TEMET_WORK_STATUSLINE=1` set. It writes that command's output and exits
with its code, so the person's line looks as before; with no command of the person's it
writes nothing and exits 0. Run with `TEMET_WORK_STATUSLINE` set, it does nothing.
Each Antigravity CLI agent starts with `"${TEMET_WORK_BIN:-temet-work}" statusline agy` in the
same way, shown below Antigravity CLI's own line (`stack_with_default`). On the first line that
names a conversation the command keeps its folder and the SHA-256 digest of the agent's secret,
which it reads from `TEMET_WORK_AGENT_TOKEN`, in `sessions/agy-CONVERSATION.json` under the same
state folder; it never changes that file, and writes none when that variable is missing or empty. It
then runs `statusLine.command` from `~/.gemini/antigravity-cli/settings.json` as above. A record
that cannot be written is reported on standard error, and the person's command still runs.
The hidden command `temet-work has-session RUNTIME FOLDER ID` says whether the runtime can
resume its session ID in FOLDER on the machine it runs on: the id is a UUID and the session's
own file is the one a resume in FOLDER would open, a Claude Code transcript in the folder's own
project under `CLAUDE_CONFIG_DIR` (else `~/.claude`), a Codex rollout that ran in FOLDER
under `CODEX_HOME` (else `~/.codex`), or an Antigravity CLI conversation whose record names
FOLDER and whose file is `conversations/ID.db` under `~/.gemini/antigravity-cli`. It exits 0 when it can, and 1 with the reason on one line
of standard error when it cannot or the runtime resumes no session. It reads whether the file is
there, for Codex the rollout's first line and for `agy` the record, and writes nothing. The daemon runs it on an
agent's machine before it resumes a lost agent's session there.
`docs/configuration.md`, "A checkout on another machine", says how to set up a checkout on
another machine.

Review rounds in an issue's status and `temet-work thread` show the change's added and
removed lines and changed files per repository, the count and first five paths opened
by the reviewer, and the elapsed time. Unavailable facts say `unread`; a read with no
opened paths says `0`. These figures do not change whether a verdict is accepted.

The hidden `agent-usage RUNTIME` command accepts `--opened --since MS` to print a JSON
object with an `opened` list from the runtime's session file. `MS` is a Unix timestamp in
milliseconds; the existing folder and session arguments locate the session. It prints
nothing when the runtime has no reader or the transcript cannot be read.

The MCP tool `resume_agent` under `--allow act` takes an `agent` string and an optional
`at` point id. Like `temet-work resume-agent AGENT`, it resumes the whole session with
its original id when the point is omitted. Both forms keep the runtime, model, effort
and account. The resumed session gets a new agent id and secret, and records `resumed_from`.
A person controls when it stops through Stop; the issue's stage does not stop it or remind
it. The command records the resume request and acknowledges it as resuming. Validation failures
return a refusal. A later copy, harness or runner failure appears under Problems in
`status`. A failed copy starts no terminal and never falls back to the whole session.
If the machine has no free session slot or the stage lacks a required plugin, request
the point again once the machine or plugin is available.
Only the latest agent of its role can be resumed, before a move or unassignment, with the
daemon running and its original session, runtime and placement still available.

### Data for an open issue

`issue ISSUE --json` returns the last tracker sync's `text`, `labels` (name and colour),
`assignees`, `author`, `opened_ms`, `closed_ms` and `comments`. Missing metadata is null
or an empty list. It makes no tracker request; before a successful sync it is refused.
The cache normally syncs open issues, so a closed time is available only if the tracker
returned one. Times are milliseconds since 1970.

`ci ISSUE --json` returns an array of pull requests: `project`, `number`, `title`, `state`,
`base`, `url` and `checks`. Each check has `name`, `state`, `link` and `output` (when
available). Pull states are open, draft, conflicting, closed or merged.

`change ISSUE [PROJECT] --json` returns `pulls`, each with `project`, `number` and `files`.
A file has `path`, `added` and `removed`; binary line counts are null. Renames are shown
as removal and addition. Hidden paths are excluded. `--json` and `--by-commit` cannot
be combined.

`timeline ISSUE --json [--before POSITION]` returns the issue's Activity: at most 48
`entries`, newest first, `earlier` (how many more there are) and `before` (the next cursor,
or null). It holds only the events a person sees in the app's Activity card: the kinds
listed in `SHOWN` in `crates/model/src/pane.rs`, and of an agent's state changes only those
where the agent ended, lost its program, stopped on an error or is blocked. `earlier` counts
those events only, so a page holds 48 shown entries whenever that many are left. Each entry
has `at_ms`, `kind`, `words`, optional `agent`, `machine` and `about`. The app still filters
each page itself, and when a page from an older daemon shows nothing while `earlier` is
above zero, it reads the page before it at once. The text form reads every event, oldest
first, with `--after`. `thread` is an alias of `timeline`. The data form
uses `before`, a stream position, rather than the text form's `after` cursor.

The corresponding command objects carry `json: true`; data is JSON text in `Reply::Done`.
Failures use `Reply::Refused` with the reason.

A refiner files a piece with `temet-work file PROJECT TITLE BODY --part-of ISSUE`, naming
its current refining issue. The piece stays in that project's group and inherits the
parent's milestone unless one is given. `--depends-on` orders pieces as it orders other
issues. After the refiner records the parent plan, the parent waits without an author
and closes with a comment naming the pieces when all are done, by merging or tracker close.
