# Watching the work

Every view reads the same daemon, so they agree. None of the reading commands changes anything.

## The command line

```sh
temet-work status
```

`status` lists each issue with its stage, each agent with what it is doing, and the decisions, rules and problems that need you. `temet-work status --json` prints the same state as data.

```text
Issues
  watch#12  review, round 1  Ring the clock at midnight
  watch#15  implement, round 1, waiting to start  Set the clock from the Palace time
  watch#21  plan-review, round 1, with the arbiter  Light the lamps at dusk
  watch#30  plan, round 1  List each watchman's rounds on the board
```

Each issue's line names its stage in the project's flow and the round, and says when the stage waits to start or the arbiter is ruling. An issue whose milestone runs only to an earlier stage says so, as `Hogswatch release runs only to plan-review`. A new issue that no refiner has taken yet says `new`. Under Waiting, `status` says why an issue that could go on does not, such as no free session on a machine, a branch checked out in another folder, or an open dependency.

To look closer:

| Command | What it shows |
|---|---|
| `temet-work issue watch#12` | The issue in full: its text from the last sync, its plan, pull requests, review rounds with each point and the author's reply, its agents with their runtime, model and effort, and its steps, each one run of a stage |
| `temet-work brief print watch#12` | What each stage of the issue's workflow tells its session, each part with the file it comes from |
| `temet-work schedule watch` | The project's schedules and yours, with their next time and last run ([Schedules](schedules.md)) |
| `temet-work notices` | What waits on a person now: a start that failed, a stage held, a stage file that does not read, a schedule run that failed |
| `temet-work screen AGENT` | What the agent's terminal shows now; `AGENT` is the name `status` gives, such as `author-3` |
| `temet-work thread watch#12` | The issue's recorded activity |
| `temet-work notes watch#12` | The notes the agents recorded on the issue |
| `temet-work change watch#12` | Each open pull request of the issue whole, read from the code host |
| `temet-work ci watch#12` | Each check of the issue's pull requests, and the output of each failing one |
| `temet-work settings watch#12 --role reviewer` | Each setting in effect, and the level that set it |
| `temet-work health` | Whether the daemon answers, its readings against their budgets, and any open health problem |

An issue's line ends with its latest escalation, such as an author stepping up after a send-back, and says when an agent was stopped by a person.

## The desktop app

Run `temet-work` with no arguments at a desktop, or open `temet-work-app` from your launcher ([Install](install.md) says how it is installed). The window draws each project's issues on a board of stages or as milestone lists, the agents of each group, and the selected issue with its stages, notes and decisions. It sends the same commands as the command line, including adding a project and managing agents and groups.

### More than one daemon

Each window follows one daemon. The button after **Daemon** in the status bar names it: `Default` is your own daemon at its usual socket. Daemons that share a database already show the same agents, so one window is enough for them. A daemon with a database of its own, such as one started to try a branch, needs its own window:

1. Click the name in the status bar.
2. Under **Name**, type what to call the daemon. Under **Socket**, give the path from its line `temet-workd: listening at ...`.
3. Press **Add**, then **Open** beside it.

The daemon opens in a second window on its Agents page, with each agent's issue and state, and the blocked ones first. Click an agent to read its screen, and press **Stop** there to stop it. What you do in a window goes to that window's daemon only.

The app does not look for daemons and connects to one only while its window is open. The remove button takes a daemon off the list and leaves the daemon running. When a daemon stops, its window shows its agents' states as not known. When it starts again, the window shows the new board and closes the session you had open, because the new daemon may hold other agents. Problems you cleared are listed again. A reason you typed to overturn a decision is cleared, because the new daemon may give that number to another decision, and the window says how many it cleared. Anything else you typed and did not send stays.

## The status page

For people who filed the issues and have no terminal, the daemon can serve a read-only page. Turn it on in the machine file with an address and port, read when the daemon starts:

```toml
# ~/.config/temet-work/config.toml
web = "100.64.0.1:8040"
```

Without `web` the daemon opens no TCP port. Make the page's token, and open the page once with it:

```sh
temet-work web-token
```

The command prints the path of the token file, not the token. Send the token as `Authorization: Bearer TOKEN`, or open `http://ADDRESS:PORT/?token=TOKEN` once; the answer sets a cookie. The page shows, for each project, what waits on a person first: decisions not yet past their issue's merge, approved pull requests that wait for you to merge them, issues with a problem or stopped by a person, and whether the daemon is held. Then it shows each open issue, and the issues done in the last 14 days.

The traffic is not encrypted: serve it on a private network such as a tailnet, or behind a proxy that adds TLS. `/health` is the one path that needs no token. [The status page](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#the-status-page) lists every path and limit.

## In Claude Code

The `temet-work` plugin gives a Claude Code session temet-work's MCP tools and seven skills. It needs Claude Code 2.1.271 or later, `temet-work` on the session's `PATH` ([Install](install.md)) and a daemon that answers `temet-work health`.

```sh
claude plugin marketplace add temet-ai/ask-kit
claude plugin install temet-work@temet-ai
```

If you added the `temet-ai` marketplace earlier, refresh it before you install: `claude plugin marketplace update temet-ai`.

The tools only read unless you choose otherwise. To add the tools that change work, install with the `act` choice, or pick it later in Claude Code under `/config`:

```sh
claude plugin install temet-work@temet-ai --config mcp_access=act
```

The choice decides which tools the session is offered. The daemon still checks who sent each command. A person's commands need your person token in the session's environment, so start the session with it only when you want Claude to act as you:

```sh
TEMET_WORK_PERSON_TOKEN="$(cat ~/.config/temet-work/person-token)" claude
```

The skills run `temet-work` in the session's shell, under that shell's own permissions. The `mcp_access` choice does not limit them.

| Skill | What it does |
|---|---|
| `/temet-work:temet-schedules` | Lists, adds, tests and runs a project's schedules |
| `/temet-work:triage` | Gives a new issue the area labels and milestone that fit |
| `/temet-work:morning-report` | Says what merged, what failed and what waits on you |
| `/temet-work:morning-cleanup` | Cleans up after finished issues on every machine |
| `/temet-work:docs-check` | Files one issue for documents that name what the code no longer has |
| `/temet-work:release-notes` | Drafts a GitHub release; it needs `python3` and a signed-in `gh` |
| `/temet-work:disk-sweep` | Removes old build output from this machine; it needs `python3` |

A schedule can start a session with one of these skills. Install the plugin on each machine that may run the schedule, in the Claude account its sessions use. A scheduled session has no person token. It changes only what its schedule's [`allow` list](../configuration.md#what-a-scheduled-session-may-change) names.

## The MCP server

Another MCP client can start the same server itself. `temet-work mcp` serves the views and commands as MCP tools over standard input and output.

At the default, `--allow read`, it offers `status`, `issue`, `closed`, `screen`, `settings`, `timeline`, `decisions`, `notes`, `scores`, `experiments`, `change`, `show`, `search`, `ci` and `tracker`. With `--allow act` it adds the commands that change something: `note`, `tell`, `plan`, `ready`, `review`, `rule`, `choose`, `overturn`, `proposal`, `hold`, `resume`, `move`, `refine`, `depend`, `stop`, `start`, `assign`, `unassign`, `file`, `label`, `assign_milestone`, `investigated`, `set` and `unset`. A tool above the server's level is not listed, and calling it is refused.

The daemon checks who sent each command. A client with no agent identity is a person's, and the person commands among the `act` tools work only when the client's environment holds `TEMET_WORK_PERSON_TOKEN`; [Decisions and rules](decisions.md) lists which commands are a person's.
