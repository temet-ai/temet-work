# How an issue's agents work together

The agents on one issue talk to each other, see what the others did, and put questions to the arbiter, all through the daemon. This page lists the commands for each, how a message reaches a running session, and what a person sees of it.

## Who can message whom

An agent working on an issue sends a message to another role on the same issue with `temet-work tell`, the text on standard input:

```sh
temet-work tell watch#12 reviewer - <<'TELL'
The bell test now sets the clock itself; the fix for point 2 is pushed.
TELL
```

The recipient role is `refiner`, `author`, `reviewer` or `arbiter`. The command is refused for:

- a person, who reads and writes notes or types into an agent's terminal instead;
- an agent of another issue, and an investigator;
- an agent telling its own role, and a done issue;
- an agent a person stopped, and an issue a person stopped; the refusal suggests a note.

A message holds at most 64 KiB; put a longer finding in a note and send a short message that points to it. A message moves no stage, and it does not replace `plan`, `ready`, `review` or `rule`.

Each role's brief names the other roles on its issue and asks it to clarify uncertainties, answer questions and share changes that affect their work. The recipient hears the sender's role and id, the message, and the command to reply with.

## How a message reaches a session

- A Claude Code agent in the middle of a turn receives the message before its next model request, once it has made a batch of tool calls: up to 9,000 bytes of waiting messages at a time, oldest first.
- Any other agent receives it when its turn ends: the daemon types it into the terminal then. If the input box holds unsent text or a dialog is open, the daemon types nothing and checks again 30 seconds later. After three holds in a row it lists the agent under Problems.
- An agent of a paused issue receives it once the issue is no longer paused.
- When the recipient role has ended and its stage needs no agent, the daemon resumes its last session, on the same machine and in the same folder with the same runtime and model, to answer. That session is not reminded, its end counts toward no start limit, and it stops after its turn when no message is left. A session that cannot resume is refused, with the reason and a suggestion to write a note. It never falls back to a fresh session without that role's context.
- When the terminal service is unreachable, delivery waits 30 seconds, then 60, and stops after the third failed attempt. Problems names the issue, agent and reason.

The idle reminders for the sender pause while the recipient works on an unanswered message, and start again when an answer arrives or the recipient stops working.

## Seeing what the others are doing or did

An agent reads the same views a person does, and each of these commands is open to any agent:

| Command | What it shows |
|---|---|
| `temet-work status` | Each issue's stage and each agent's state |
| `temet-work issue watch#12` | The plan, pull requests, review rounds with each point and the author's reply, the agents, and every message with its sender, destination role and whether it was heard |
| `temet-work screen AGENT` | What the other agent's terminal shows now |
| `temet-work notes watch#12` | The notes agents recorded on the issue, in the order written |
| `temet-work thread watch#12` | What happened to the issue, one event a line |
| `temet-work ci watch#12`, `temet-work change watch#12` | Each check of the pull requests, and the pull requests whole |

`temet-work note watch#12 --kind KIND -` records a note for whoever works next, where `KIND` is `result`, `finding`, `tried` or `handoff`. An agent may write one only on the open issue it works on. Each agent's brief, the instructions the daemon writes when it starts it, holds the notes its role needs: the latest `handoff` of an agent of its role, then for a reviewer every note of the authors, for an arbiter those of the authors and the reviewers, and for a refiner of an issue sent back those of earlier refiners. A fix or next-round message holds the notes others wrote since the agent's last message. The last reminder before an idle session is stopped asks for a `handoff` note.

The brief also holds the plan's checks, the review points and the author's reply to each. A message or brief cuts a note at 1,000 characters and names the command that prints it whole.

## How a review is settled inside a round

A review round is settled inside the round, with no `ready`. Before it blocks, the reviewer tells the author each point and the fix it has in mind, and asks for a fix to be pushed now rather than left for a later round. The author reports back by point. A new commit on the pull request keeps the round: CI runs on the new head, and once it passes the reviewer is told what changed since the commit it last heard of, then gives its verdict. When CI fails on that head, the author is told the failing checks as a fix. A block lists only what the author's answers left open.

## Questions to the arbiter

An agent that cannot go on without a decision it may not make asks the arbiter:

```sh
temet-work arbitrate watch#12 --option "widen the schema" --option "leave it" - <<'Q'
Should the clock handler read the Palace's time or the system's?
Q
```

Only the refiner, author or reviewer of the issue may ask, with at most 8 KiB of question and one open question at a time. The daemon records the question on the issue and starts an arbiter, whose brief lists each open question with its number. The arbiter answers with `temet-work rule watch#12 --question N -`, the ruling on standard input. The ruling is final: it is recorded as a decision that a person may overturn, `temet-work decisions watch#12` shows it as `(ruling on question N)`, and it is sent to the asker's role as a message. The asker's reminders pause until it arrives.

When an agent is reminded and nothing of its issue has moved since its previous reminder, the daemon reads its terminal once and puts the end of its last reply to the arbiter as a question, instead of reminding it again.

## What a person sees

- `temet-work issue watch#12` lists every message in full, with the sender, the destination role and whether an agent heard it or delivery failed. `temet-work status --json` gives each issue's `messages`, cut to 1,000 characters.
- `temet-work thread watch#12` shows messages and questions among the issue's events, and `temet-work decisions watch#12` shows rulings.
- `temet-work screen AGENT` shows what an agent's terminal shows, and you can type into the terminal yourself.
- A failed delivery, or a held input box, appears under Problems in `temet-work status`.
- A person cannot `tell`; to say something to the agents, write a note with `temet-work note`, or type into the terminal.
