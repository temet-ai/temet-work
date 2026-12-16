# Agents and runtimes

Each role of an issue runs on a runtime, a model and an effort, which you set for the machine, a group or one issue.

An agent is a running session of a coding tool. It starts from an `[[agent]]` entry, a runtime, a model and an effort, and a group says which entry each role starts as.

## Define `[[agent]]` entries

An `[[agent]]` entry in the machine file defines one:

```toml
# ~/.config/temet-work/config.toml
[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "quick"
runtime = "claude"
model = "sonnet"
effort = "medium"
escalate_to = "deep"
```

`runtime` is the runtime's id in this build. `temet-work parts` lists them: `claude` (Claude Code), `codex` (Codex CLI), `gemini` (Gemini CLI), `opencode` and `agy` (Antigravity CLI). The model and effort are named as the runtime names them, and an effort or model the runtime does not take is refused with the ones it takes.

| Runtime | Models | Efforts |
|---|---|---|
| `claude` | `opus`, `sonnet`, `haiku`, `fable`, `opusplan`, `default`, `claude-*` | `low`, `medium`, `high`, `xhigh`, `max` |
| `codex` | `gpt-*`, `o1*`, `o3*`, `o4*`, `codex-*` | `minimal`, `low`, `medium`, `high`, `xhigh` |
| `gemini` | `gemini-*`, `auto`, `pro`, `flash`, `flash-lite` | none |
| `opencode` | `provider/model`, such as `openrouter/google/gemini-2.5-pro` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, as the model's provider allows |
| `agy` | `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-carbon`, `claude-opus-5-5`, `claude-sonnet-5-5` | `low`, `medium`, `high`, `xhigh`; a model without `xhigh` runs at `high` |

The same changes from the command line, applied as a save of the file:

```sh
temet-work agent add deep runtime=claude model=opus effort=high
temet-work agent set quick effort=low
```

## Give roles their entries

A group's `does` lists the work it does, and it names an `[[agent]]` entry for it:

```toml
[[group]]
id = "night"
projects = ["watch"]
does = ["refine", "author", "review", "arbitrate"]
agent = "quick"
agents = { refiner = "deep", arbiter = "deep" }
```

`agent` covers every role the group starts. `agents` names one for a single role, from refiner, author, reviewer, arbiter, investigator and analyst, and wins over `agent`. A role with no agent is refused when the file is read.

| Work in `does` | What the group does | Issue stage it covers |
|---|---|---|
| `refine` | Starts a refiner on each new issue it takes | refining |
| `author` | Starts an author on a ready issue once a work folder is free | working, fixing |
| `review` | Starts the reviewer of each round | in review |
| `arbitrate` | Starts the arbiter when a block goes to it | arbitration |
| `investigate` | Starts an investigator when open issues run low; it reads the project and files new issues | none |
| `analyse` | Starts an analyst that studies how past issues scored and offers one change to try; it needs `analyst_budget` above 0 ([Analyses](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#analyses)) | none |

Two groups that do the same work for the same project and milestone are refused when the file is read, because only one group can do it. `temet-work check` prints each agent with the program and arguments it would start.

## Route some work to other entries

A `[[route]]` sends the work it names to a list of entries, whatever the project's stage file or the group says. This one gives every reviewer `deep`, or `second` on a machine that may not start Claude Code:

```toml
[[machine]]
id = "quirm"
runtimes = ["codex"]

[[route]]
id = "reviews"
roles = ["reviewer"]
use = ["deep", "second"]
```

A route can also name `projects`, `areas`, `stages`, `reviewers` and `machines`. Where two match the same work, give one a higher `priority`. Run `temet-work check` to see what each route starts on each machine, and `temet-work settings watch#12` to see what an issue's next agents run and why. Neither starts anything. See [Routes](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#routes).

## Set another agent for one issue or role

An issue's own setting wins over the group's agent. You set the runtime, model and effort for one issue and one role:

```sh
temet-work set watch#12 --role author model opus
temet-work unset watch#12 --role author model
temet-work settings watch#12 --role author
```

A plain `model` is recorded for the runtime that role's agent runs, so `model opus` on a `claude` author is recorded as `model.claude`. Unsetting restores the group's agent. Working and fixing use the author's settings, and the other roles have their own. A refiner's plan may also name a lighter `model` or `effort` for the issue's author. `runtime`, `model` and `effort` are taken for one issue only: a value at the project, milestone or global level is not read.

## Escalation

An author whose issue keeps going back steps up. From the second send-back, each one raises the effort by one level, up to `effort_cap` (`high` unless set). After that the author becomes the agent named by `escalate_to`, which may be another runtime. The first send-back never escalates. A send-back the change did not earn, such as a conflict with the branch it merges into, a pull request a person closed or a merge the code host refused, is not counted. An effort you set for the issue holds, so the effort does not rise and neither does the agent; a runtime or model you set holds the agent. See [Escalation](https://github.com/temet-ai/temet-work/blob/main/docs/settings.md#escalation) for the full list.

## What an agent may do without asking

The `permission` setting says what an agent's runtime lets it do without asking. It is `auto` unless set, and each runtime maps it to its own flags; a permission a runtime does not take is refused and `temet-work check` names it. [Settings](https://github.com/temet-ai/temet-work/blob/main/docs/settings.md#what-each-runtime-takes) has the table for each runtime.
