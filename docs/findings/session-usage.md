---
session_id:
  - b706b64e-e92f-46bd-a0dc-30270a35fb79
---

# Session usage: what Claude Code and Codex files say about an agent's context

Claude Code 2.1.333 and Codex 0.172.0 on omit, 1 December 2026. Each field below was checked
against real session files of those versions on this machine, read with `jq` for their keys
and counts only. No text from those files is copied here; the examples in the readers' tests
are made up. The readers are `crates/services/claude/src/harness/usage.rs` and
`crates/services/codex/src/harness/usage.rs`, and `temet-work agent-usage` runs them on an
agent's machine (`docs/privacy.md`).

## Answer

Both files say how full an agent's context is and how many tokens it has used, and a reader
finds the right file for each agent. Neither says what a running session has cost. Claude Code's
file does not name its model's context window, so the window comes from a table in the claude
service; Codex's file gives it.

## Claude Code 2.1.333: the transcript

| What | Where |
|---|---|
| The file | `projects/<folder>/<session id>.jsonl` under `CLAUDE_CONFIG_DIR`, else `~/.claude`. The folder is the working folder with `/` and `.` written as `-`; the reader looks in every folder for the id, so it does not need to know how the name is made. |
| Which agent | The session id. Claude Code 2.1.333 takes `--session-id UUID`, so each agent is started with a fresh one, logged with its start. |
| A model call | A line whose `type` is `assistant`, with `message.id`, `message.model` and `message.usage`. |
| Its tokens | `message.usage.input_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens` and `output_tokens`. `usage` also holds `cache_creation`, `server_tool_use`, `service_tier`, `speed`, `inference_geo`, `iterations` and others, which the reader does not use. |
| Context | The sum of those four on the last model call: what it took in and gave out, which the next call starts from. |
| Usage | The same sum over every model call, each `message.id` counted once. A call writes one line per content block, and each line repeats the call's usage: this session's transcript held 322 `assistant` lines for 160 ids, and no id carried two different usages. |
| Window | Not in the file. A table keyed by `message.model` gives it: `claude-fable-5-2`, `claude-opus-5-5`, `claude-sonnet-5-5` and `claude-haiku-5-5` each have 1,000,000 tokens by default (<https://platform.claude.com/docs/en/models/overview> and <https://platform.claude.com/docs/en/build-with-claude/context-windows>, read on 1 December 2026). A model not in the table gives no window, and the row shows the count with no gauge. |
| Skipped | Lines whose model is `<synthetic>`: Claude Code writes them itself, as for an API error, with every count 0 and no model call behind them. A line that is not JSON, as a last line still being written. |
| Cost | `cost-state` lines carry `totalCostUSD` and a `costUSD` for each model, but Claude Code writes them when a session exits, beside its `last-prompt` and `bridge-session` lines; a resumed session writes more at its next exit. This session's transcript, with 160 model calls, held none while it ran. For a running agent the figure is missing or from before its last resume, so the reader takes no cost from it (decision 112). |

## Codex 0.172.0: the rollout

| What | Where |
|---|---|
| The file | `sessions/YYYY/MM/DD/rollout-<local time>-<id>.jsonl` under `CODEX_HOME`, else `~/.codex`. The day folders are the machine's own date, so the reader looks from the day before the agent's start in UTC on. |
| Which agent | Codex takes no session id at its start. The first line, `session_meta`, has `payload.cwd`, the agent's folder, and `payload.timestamp`, when the session began, at or after the agent's start. Readers of one project share one folder, so the first user message, the agent's task, tells two of them apart; it is compared by SHA-256. After a daemon restart the task is not known, and the earliest rollout that fits the rest is read (decision 113). |
| The first user message | Codex 0.172.0 writes no `user_message` event. The prompt is an `event_msg` whose `payload.type` is `item_completed`, with `payload.item.type` `UserMessage` and the text in `payload.item.content[].text`. It also comes back as the second `response_item` message whose role is `user`; the first holds `AGENTS.md` and the environment, so it is not used. The reader also takes `user_message` with `payload.message`, which older versions wrote. |
| Not the agent's | A rollout whose `payload.source` is `{"subagent": ...}`, such as the reviewer `--approve-for-me` starts in the same folder. An interactive session's source is `cli`. |
| A count | An `event_msg` whose `payload.type` is `token_count`. Its `payload.info` is null in some, as before the first model call; the reader takes the last one whose `info` is not null. |
| Context | `info.last_token_usage.total_tokens`. Beside it are `input_tokens`, `cached_input_tokens`, `cache_write_input_tokens`, `output_tokens` and `reasoning_output_tokens`. |
| Usage | `info.total_token_usage.total_tokens`, cached input included, as Codex counts it. |
| Window | `info.model_context_window` (258,400 in the rollout checked). `session_meta` also has a `context_window` object, which holds a window id and no size. |
| Cost | No key in the rollout names a cost. |

## Checked

`temet-work agent-usage claude --session-id ID` on this session's transcript gave the sum of the
last call's four counts and the sum over distinct ids, the same as `jq` gave over the file.
`temet-work agent-usage codex --folder F --started MS` on a Codex 0.172.0 rollout of
30 November 2026 gave `info.last_token_usage.total_tokens`, `info.model_context_window` and
`info.total_token_usage.total_tokens` of its last `token_count`, the same as `jq` gave.
