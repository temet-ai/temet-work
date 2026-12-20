//! `temet-work mcp`: the daemon's commands as MCP tools over standard input and
//! output. At `read`, the default, it offers the views and reads of code, at `act` also
//! the commands that change things; a tool above its level is unlisted and refused.

use serde_json::{Value, json};
use temet_work_core::ids::{AgentId, DecisionId, IssueId, MachineId, ProjectId, RuleId};
use temet_work_core::model::{Check, Plan, Role};
use temet_work_core::settings::{Target, Value as Setting};
use temet_work_core::{At, Command, Request, Verdict};

use crate::socket::Reply;

/// What the server lets its client do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Read the views.
    Read,
    /// Read the views and run the commands that move work.
    Act,
}

/// The protocol version answered when the client names none.
pub const PROTOCOL: &str = "2025-06-18";

struct Tool {
    name: &'static str,
    description: &'static str,
    acts: bool,
    schema: Value,
}

fn issue_field() -> Value {
    json!({"type": "string", "description": "The issue as project#key, such as radar#44."})
}

fn agent_field() -> Value {
    json!({"type": "string", "description": "The agent's id, such as author-3."})
}

fn milestone_project_field() -> Value {
    json!({"type": "string", "description": "The project or area id."})
}

fn milestone_field() -> Value {
    json!({"type": "string", "description": "The milestone's name."})
}

fn milestone_time_field() -> Value {
    json!({"type": "string", "description": "hh:mm (the next such time) or yyyy-mm-dd hh:mm, in this machine's local time; left out, it happens now."})
}

/// The `project`, `group` and `agent` tools: the command line's words, built from the
/// arguments, read as the command line reads them.
fn machine(kind: &str, args: &Value) -> Result<Command, String> {
    let verb = text(args, "verb")?;
    let id = text(args, "id")?;
    let keys: &[&str] = match kind {
        "project" => &["authors", "path"],
        "group" => &["name", "projects", "milestones", "does", "agent"],
        _ => &["runtime", "model", "effort"],
    };
    let mut words = Vec::new();
    for key in keys {
        match args.get(*key) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => words.push(format!("{key}={s}")),
            Some(Value::Array(items)) => {
                let items: Option<Vec<&str>> = items.iter().map(Value::as_str).collect();
                let items = items.ok_or_else(|| format!("{key} is a list of text"))?;
                words.push(format!("{key}={}", items.join(",")));
            }
            Some(_) => return Err(format!("{key} is text")),
        }
    }
    let mut line = vec![kind.to_string(), verb.clone()];
    if kind == "project" && verb == "add" {
        line.push(id);
        for key in ["path", "authors", "group", "agent"] {
            if let Some(v) = args.get(key).and_then(Value::as_str) {
                line.push(format!("--{key}"));
                line.push(v.to_string());
            }
        }
    } else {
        line.push(id);
        line.extend(words);
    }
    crate::cli::request(&line, None, |_| Err("no files".into())).map(|r| r.command)
}

/// The schedule reads: the command line's words, built from the arguments, read as the
/// command line reads them.
fn schedule(name: &str, args: &Value) -> Result<Command, String> {
    let mut line = vec!["schedule".to_string(), text(args, "project")?];
    let verb = name.strip_prefix("schedule_").unwrap_or("list");
    line.push(verb.into());
    match verb {
        "test" => {
            line.push(text(args, "name")?);
            if let Some(event) = args.get("event").filter(|v| !v.is_null()) {
                line.extend(["--event".into(), text(event, "kind")?]);
                let fields = event.as_object().ok_or("event is an object")?;
                for (key, value) in fields.iter().filter(|(key, _)| *key != "kind") {
                    let value = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    line.push(format!("{key}={value}"));
                }
            }
        }
        "match" => {
            line.extend([text(args, "kind")?, text(args, "key")?]);
            line.push(match args.get("pattern") {
                Some(list @ Value::Array(_)) => list.to_string(),
                _ => text(args, "pattern")?,
            });
        }
        "report" => {
            line.push(text(args, "name")?);
            line.push(number(args, "run")?.to_string());
        }
        "copy" => line.push(text(args, "name")?),
        _ => {}
    }
    crate::cli::request(&line, None, |_| Err("no files".into())).map(|r| r.command)
}

fn project_id_field() -> Value {
    json!({"type": "string", "description": "The project id."})
}

/// The milestone commands: `name` is the tool's name after `milestone_`.
fn milestone(name: &str, args: &Value) -> Result<Command, String> {
    use temet_work_core::ids::MilestoneId;
    use temet_work_core::milestone_run::{Action, parse_at};
    let project = ProjectId::new(text(args, "project")?);
    let milestone = MilestoneId::new(text(args, "milestone")?);
    let at_ms = match args.get("at").and_then(Value::as_str) {
        Some(t) => Some(parse_at(
            t,
            crate::now_ms(),
            crate::cli::local_offset_secs()?,
        )?),
        None => None,
    };
    Ok(match name {
        "run" => Command::RunMilestone {
            guard: Default::default(),
            project,
            milestone,
            until: args.get("until").and_then(Value::as_str).map(str::to_owned),
            at_ms,
        },
        "pause" => Command::PauseMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
        "resume" => Command::ResumeMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
        "stop" => Command::StopMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
        _ => Command::CancelMilestoneAt {
            guard: Default::default(),
            project,
            milestone,
            action: Action::parse(&text(args, "action")?)?,
        },
    })
}

fn target_field() -> Value {
    json!({"type": "string", "description": "global, an area or project id, a milestone as project:Milestone name, or an issue as project#key."})
}

fn role_field() -> Value {
    json!({"type": "string", "enum": ["refiner", "author", "reviewer", "arbiter", "investigator", "analyst"], "description": "The role the setting is for; every role when left out."})
}

fn at_field() -> Value {
    json!({"type": "string", "description": "Where to read: an issue as project#key for its pull request's head, or a commit id; the default branch's head when left out."})
}

/// Where `show` or `search` reads, from `at`; the default branch's head when
/// it is left out or empty.
fn at(args: &Value) -> Option<At> {
    args.get("at")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| At::parse(s.trim()))
}

fn role(args: &Value) -> Result<Option<Role>, String> {
    args.get("role")
        .and_then(Value::as_str)
        .map(Role::parse)
        .transpose()
}

fn target(args: &Value) -> Result<Target, String> {
    text(args, "target").map(|t| Target::parse(&t))
}

/// A setting's value from JSON, for a plan's `settings`.
fn setting(value: &Value) -> Result<Setting, String> {
    match value {
        Value::Bool(b) => Ok(Setting::Flag(*b)),
        Value::Number(n) => n
            .as_u64()
            .map(Setting::Number)
            .ok_or_else(|| format!("{n} is not a whole number")),
        Value::String(t) => Ok(Setting::Text(t.clone())),
        other => Err(format!("a setting takes a single value, not {other}")),
    }
}

fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "status",
            description: "The whole state: projects, groups, issues and their stages, agents and what each is doing, decisions, and what is wrong now.",
            acts: false,
            schema: json!({"type": "object", "properties": {}}),
        },
        Tool {
            name: "issue",
            description: "One issue in full: its stage, its text from its tracker's last sync (or why that was not read), plan, pull request, what it is to fix, its review rounds with each point, the author's reply and the point's state, its dependencies and its agents.",
            acts: false,
            schema: json!({"type": "object", "properties": {"json": {"type": "boolean"}, "issue": issue_field()}, "required": ["issue"]}),
        },
        Tool {
            name: "notes",
            description: "The notes on an issue, done or open, in the order they were written, each whole with its writer, stage and round; or with search, the notes on any issue whose text holds every word, newest first. A page at a time: after is the number the last page ended with. An issue's last page ends with the after that reads only the notes written since, so read later with it instead of reading every note again.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "kind": {"type": "string", "enum": ["result", "finding", "tried", "handoff"]},
                "stage": {"type": "string", "description": "Only notes this stage wrote: refine, author, review or arbitrate."},
                "search": {"type": "string", "description": "Words to find in every issue's notes, instead of an issue."},
                "project": {"type": "string", "description": "For a search, only this project's issues."},
                "after": {"type": "string"}
            }}),
        },
        Tool {
            name: "thread",
            description: "The issue's recorded activity, including agent starts, notes and stage changes. Same paginated history as timeline; read notes for full findings and handoffs. after continues the previous page.",
            acts: false,
            schema: json!({"type": "object", "properties": {"json": {"type": "boolean"}, "issue": issue_field(), "before": {"type": "string"}, "after": {"type": "string"}}, "required": ["issue"]}),
        },
        Tool {
            name: "timeline",
            description: "What happened to an issue, done or open: one event a line, with its time in milliseconds since 1970 and its kind. A page at a time.",
            acts: false,
            schema: json!({"type": "object", "properties": {"json": {"type": "boolean"}, "issue": issue_field(), "before": {"type": "string"}, "after": {"type": "string"}}, "required": ["issue"]}),
        },
        Tool {
            name: "runs",
            description: "The issue's runs by stage, from refining to merging: each run's agent, role, machine, runtime, model, effort, start, end, round, how it ended and, for a review or an arbiter, its verdict. As JSON.",
            acts: false,
            schema: json!({"type": "object", "properties": {"issue": issue_field()}, "required": ["issue"]}),
        },
        Tool {
            name: "scores",
            description: "Issues and steps scored from what happened to them: merges, review rounds, CI failures, escalations, a person's overturns, moves, re-runs and corrections, and reverts, grouped by brief, agent, stage, workflow, project, lessons, corpus or piece, each group with its count and 95% intervals. since is YYYY-MM-DD.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "by": {"type": "string", "enum": ["brief", "agent", "stage", "workflow", "project", "lessons", "corpus", "piece"]},
                "since": {"type": "string"}
            }}),
        },
        Tool {
            name: "experiments",
            description: "The running and finished experiments: each change tried on a share of a project's new issues, with who started it, the gate's replay report, its arms so far, and once ended its result and the outcome decision; rule trials are listed as rule-N.",
            acts: false,
            schema: json!({"type": "object", "properties": {}}),
        },
        Tool {
            name: "decisions",
            description: "The decisions made on an issue, done or open: each question, the option taken and why, and an overturn. A page at a time.",
            acts: false,
            schema: json!({"type": "object", "properties": {"issue": issue_field(), "after": {"type": "string"}}, "required": ["issue"]}),
        },
        Tool {
            name: "note",
            description: "Records a note on the open issue you work on, which reaches whoever works on it next on any machine: a result before your stage's last command, a finding the next agent should know, tried for an approach you dropped and why, or a handoff saying where the work stands before your session stops.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "kind": {"type": "string", "enum": ["result", "finding", "tried", "handoff"]},
                "text": {"type": "string"},
                "replaces": {"type": "string", "description": "The id of an earlier note on the issue that this one replaces."},
                "step": {"type": "integer", "minimum": 1, "description": "The daemon's number of the step of the issue that wrote it."}
            }, "required": ["issue", "kind", "text"]}),
        },
        Tool {
            name: "closed",
            description: "Every issue a person closed in the projects and areas a group takes issues from, one id and title to a line, in the tracker's order.",
            acts: false,
            schema: json!({"type": "object", "properties": {"group": {"type": "string", "description": "The group's id."}}, "required": ["group"]}),
        },
        Tool {
            name: "screen",
            description: "What an agent's terminal shows now.",
            acts: false,
            schema: json!({"type": "object", "properties": {"agent": agent_field()}, "required": ["agent"]}),
        },
        Tool {
            name: "settings",
            description: "Every setting in effect at a target, each with its value and the level that set it. The target is global, an area or project id, a milestone as project:Milestone name, or an issue. Use json for typed values, defaults and sources.",
            acts: false,
            schema: json!({"type": "object", "properties": {"target": target_field(), "role": role_field(), "json": {"type":"boolean"}}, "required": ["target"]}),
        },
        Tool {
            name: "change",
            description: "Each open pull request of an issue, whole: the diff from where its branch left the default branch to its head, under a line naming its project, repository, number and the two commits. With by_commit, each commit in order with its id, message and diff instead. For an issue that changes several repositories, project picks one. Read the change here; no checkout is needed.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "json": {"type": "boolean"}, "issue": issue_field(),
                "project": {"type": "string", "description": "One repository of the issue's, by project id; every one when left out."},
                "by_commit": {"type": "boolean", "description": "Each commit with its id, message and diff, instead of the whole diff."}
            }, "required": ["issue"]}),
        },
        Tool {
            name: "project_of",
            description: "The project id for an absolute folder path on a machine, or none. Outside configured folders the daemon checks the Git origin once on that machine.",
            acts: false,
            schema: json!({"type":"object","properties":{"machine":{"type":"string"},"path":{"type":"string"}},"required":["machine","path"]}),
        },
        Tool {
            name: "offers",
            description: "This build's runtime, model and effort choices with referenced and present agent paths at the project's default head, as JSON.",
            acts: false,
            schema: json!({"type":"object","properties":{"project":{"type":"string","description":"The project id."}},"required":["project"]}),
        },
        Tool {
            name: "docs",
            description: "List repository documents and ignored instructions on project machines. Requires a person token.",
            acts: false,
            schema: json!({"type":"object","properties":{"project":{"type":"string"}},"required":["project"]}),
        },
        Tool {
            name: "sessions",
            description: "List personal and agent sessions in project folders, including first prompts. Requires a person token.",
            acts: false,
            schema: json!({"type":"object","properties":{"project":{"type":"string"}},"required":["project"]}),
        },
        Tool {
            name: "show",
            description: "A file of a project's repository, or a folder's entries (a slash after each folder), at the default branch's head, at the head of an issue's pull request, or at a commit. A path, commit or pull request the repository does not have is refused with the reason.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": {"type": "string", "description": "The project id."},
                "path": {"type": "string", "description": "The path in the repository; empty for its top folder."},
                "at": at_field(),
                "on": {"type":"string","description":"Machine from docs for a local instruction path. Requires a person token."}
            }, "required": ["project"], "not":{"required":["at","on"]}, "dependentRequired":{"on":["path"]}}),
        },
        Tool {
            name: "search",
            description: "Each line of a project's repository that matches a pattern (a regular expression, as grep -E takes it), as path:line:text, at the default branch's head, at the head of an issue's pull request, or at a commit. At most 1000 lines, then a line counting the rest; says so when nothing matches.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": {"type": "string", "description": "The project id."},
                "pattern": {"type": "string", "description": "An extended regular expression."},
                "at": at_field()
            }, "required": ["project", "pattern"]}),
        },
        Tool {
            name: "schedules",
            description: "A project's schedules and the person's for it, each with its next run, last run and result, what waits in its queue and the daemon that decides it.",
            acts: false,
            schema: json!({"type": "object", "properties": {"project": project_id_field()}, "required": ["project"]}),
        },
        Tool {
            name: "schedule_test",
            description: "What a run of a schedule would do, with what would keep it waiting. It starts nothing. Give event to try a change on a schedule that starts on one.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": project_id_field(),
                "name": {"type": "string", "description": "The schedule's name."},
                "event": {"type": "object", "description": "A change: its kind, such as opened, and its fields, such as number.", "properties": {"kind": {"type": "string"}}, "required": ["kind"]}
            }, "required": ["project", "name"]}),
        },
        Tool {
            name: "schedule_match",
            description: "Which of the last 40 recorded changes of one kind a schedule's filter would accept, with the captures of each.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": project_id_field(),
                "kind": {"type": "string", "description": "The change, such as opened or merged."},
                "key": {"type": "string", "description": "The field, such as number or branch."},
                "pattern": {"type": ["string", "array"], "items": {"type": "string"}, "description": "A glob, or re: and a regular expression; a list accepts any, and ! excludes."}
            }, "required": ["project", "kind", "key", "pattern"]}),
        },
        Tool {
            name: "schedule_report",
            description: "One run of a schedule: its outcome, when and where it ran, and its kept log or note.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": project_id_field(),
                "name": {"type": "string", "description": "The schedule's name."},
                "run": {"type": "integer", "description": "The run's number, as schedules shows it."}
            }, "required": ["project", "name", "run"]}),
        },
        Tool {
            name: "schedule_gallery",
            description: "The schedules temet-work ships, with when each starts and what it does.",
            acts: false,
            schema: json!({"type": "object", "properties": {"project": project_id_field()}, "required": ["project"]}),
        },
        Tool {
            name: "schedule_copy",
            description: "The [[schedule]] table of a shipped schedule, to put in the project's .temet/flow.toml. It writes nothing.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": project_id_field(),
                "name": {"type": "string", "description": "The gallery entry's name."}
            }, "required": ["project", "name"]}),
        },
        Tool {
            name: "code",
            description: "Read a Rust or JavaScript function by name or FILE:LINE, or list calls by leaf name.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": {"type":"string"},
                "query": {"type":"string", "description":"A function name or FILE:LINE."},
                "callers": {"type":"boolean"},
                "at": {"type":"string", "description":"A hexadecimal commit id or prefix."}
            }, "required": ["project","query"]}),
        },
        Tool {
            name: "ci",
            description: "Each check of an issue's pull requests with its state (passed, failed, running, waiting, skipped, cancelled), then the output of each failing check's failed steps, whole. A failing check the code host keeps no log of, such as one an outside app reports, gives its summary and web address. CI runs the checks on every pull request: read their results here.",
            acts: false,
            schema: json!({"type": "object", "properties": {"json": {"type": "boolean"}, "issue": issue_field()}, "required": ["issue"]}),
        },
        Tool {
            name: "plan",
            description: "Give each check an observable outcome and its proof. Replace labels, functions and depends_on in full. Omitted lists are empty. Dependencies accept local keys such as 7 or qualified ids such as ankh#7.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "labels": {"type":"array","items":{"type":"string"}},
                "functions": {"type":"array","items":{"type":"string"}},
                "depends_on": {"type":"array","items":{"oneOf":[{"type":"string"},{"type":"integer","minimum":1}]}},
                "checks": {"type": "array", "minItems": 1, "items": {"type": "object", "properties": {
                    "done_when": {"type": "string"}, "proven_by": {"type": "string"}}, "required": ["done_when", "proven_by"]}},
                "repos": {"type": "array", "items": {"type": "string"}, "description": "For an issue of an area: the repositories the change needs, in the order they merge."},
                "change": {"type": "string", "enum": ["none"], "description": "Give none, with finding, when nothing needs to change. Once the plan review approves, the issue is closed with the finding, with no branch."},
                "finding": {"type": "string", "description": "Why nothing changes, in Markdown. It is posted on the issue as it stands."},
                "settings": {"type": "object", "description": "Task-level settings for this issue, such as {\"model\": \"opus\"} for a hard one. A model you set is the author's only: those of reviewers, arbiters and refiners are a person's to set. Recorded as set by you; a person can overturn them."}
            }, "required": ["issue", "checks"]}),
        },
        Tool {
            name: "ready",
            description: "The author's pull requests are open and every check of the plan holds. Their numbers are needed the first time: pull for an issue that changes one repository, pulls (repository to number) for each repository of one that changes several. The first ready after a review's block takes replies, one for each of the block's points, in their order; any other ready takes none. A ready whose pull requests add, edit or remove a file under .temet-work/ is refused, naming each file: only a person changes the project's configuration.",
            acts: true,
            schema: json!({"type": "object", "properties": {"issue": issue_field(), "pull": {"type": "string"}, "pulls": {"type": "object", "additionalProperties": {"type": "string"}}, "replies": {"type": "array", "items": {"type": "string"}, "description": "One entry for each point of the block this ready answers, in the points' order: what you did about it, or why you did not."}}, "required": ["issue"]}),
        },
        Tool {
            name: "review",
            description: "A reviewer's verdict on the round under review: approve, or block with each thing to fix. An approve passes every check of the plan and resolves every point of the round before. A block names in failed_checks each check that does not hold, and in open_points each point of the round before still not dealt with; every check it leaves out counts as passed, and every point it leaves out as resolved. A point kept open joins the block's points. On an issue that changes several repositories, a point may start with a repository's id and a colon (api: ...), and the author hears it with that repository.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "verdict": {"type": "string", "enum": ["approve", "block"]},
                "points": {"type": "array", "items": {"type": "string"}},
                "failed_checks": {"type": "array", "items": {"type": "integer", "minimum": 1}, "description": "On a block: the number of each check of the plan that does not hold, counted from 1 in the plan's order."},
                "open_points": {"type": "array", "items": {"type": "integer", "minimum": 1}, "description": "On a block after round 1: the number of each point of the round before that is still not dealt with, counted from 1 in its order."}
            }, "required": ["issue", "verdict"]}),
        },
        Tool {
            name: "rule",
            description: "The arbiter's ruling once review rounds ran out: approve to merge, or not, with the reason. With question, the ruling on that question an agent put to the arbiter instead: reason is the ruling, final, and it reaches the asker as a message.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(), "approve": {"type": "boolean"}, "reason": {"type": "string"},
                "question": {"type": "integer", "minimum": 1, "description": "The number of the open question this rules; approve is not given then."}
            }, "required": ["issue", "reason"]}),
        },
        Tool {
            name: "arbitrate",
            description: "An agent's: put a question to the arbiter of the issue you work on when you cannot go on without a decision you may not make, such as a folder your branch may not touch. Give the question and, if you weighed any, its options. The arbiter's ruling is final and reaches you as a message; your reminders pause until it does. The refiner, author and reviewer may ask; the arbiter and people may not.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "text": {"type": "string", "description": "The question."},
                "options": {"type": "array", "items": {"type": "string"}, "description": "The options you weighed, if any."}
            }, "required": ["issue", "text"]}),
        },
        Tool {
            name: "choose",
            description: "An agent's: record a choice you made on the issue you work on, as a decision a person can overturn later. Record a choice between options a person might weigh differently, such as an approach, a dependency or a scope cut, not every step. took is one of the options as written. cost is what overturning it costs: low when nothing done is thrown away, medium when some work is done again, high when the loop cannot take back what it led to. Its point is the issue's merge, after which overturning costs more. Work carries on at once: the reply names the decision.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "question": {"type": "string", "description": "What you decided, in a line."},
                "options": {"type": "array", "minItems": 2, "items": {"type": "string"}, "description": "The options you weighed, each once."},
                "took": {"type": "string", "description": "The option you took, as written among options."},
                "why": {"type": "string", "description": "Why you took it."},
                "cost": {"type": "string", "enum": ["low", "medium", "high"], "description": "What overturning it costs. A choice without one is refused."}
            }, "required": ["issue", "question", "options", "took", "why"]}),
        },
        Tool {
            name: "ask",
            description: "Ask another role on your issue for a numbered reply. Your reminders pause until it answers or the question closes. Up to 8 KiB.",
            acts: true,
            schema: json!({"type":"object", "properties":{"issue":issue_field(), "role":{"type":"string","enum":["refiner","author","reviewer"]}, "text":{"type":"string"}}, "required":["issue","role","text"]}),
        },
        Tool {
            name: "answer",
            description: "Reply once to a numbered peer question addressed to your role on this issue. Up to 8 KiB.",
            acts: true,
            schema: json!({"type":"object", "properties":{"issue":issue_field(), "question":{"type":"integer","minimum":1}, "text":{"type":"string"}}, "required":["issue","question","text"]}),
        },
        Tool {
            name: "questions",
            description: "Read up to 20 peer questions and answers in full, newest first. The optional before number is exclusive.",
            acts: false,
            schema: json!({"type":"object", "properties":{"issue":issue_field(), "before":{"type":"integer","minimum":1}}, "required":["issue"]}),
        },
        Tool {
            name: "tell",
            description: "An agent's: send a message to the agent of another role on the issue you work on: refiner, author, reviewer or arbiter. Use ask and answer for numbered replies. It arrives before that agent's next model request when it runs Claude Code, else once its turn ends; one that has ended is resumed to read it. A message moves no stage. Agents of other issues, investigators and people are not reached, and cannot send one.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "role": {"type": "string", "enum": ["refiner", "author", "reviewer", "arbiter"], "description": "The role of the agent it is for."},
                "text": {"type": "string", "description": "The message."}
            }, "required": ["issue", "role", "text"]}),
        },
        Tool {
            name: "overturn",
            description: "A person's: choose another option of a decision an agent made. The option is its number as status lists it, counted from 1; the reason is required. It sends an approved issue back to its author before it merges, and proposes a rule.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "decision": {"type": "integer", "description": "The decision's number, as status lists it."},
                "option": {"type": "integer", "description": "The option now preferred, counted from 1."},
                "reason": {"type": "string"}
            }, "required": ["decision", "option", "reason"]}),
        },
        Tool {
            name: "proposal",
            description: "A person's: keep or drop a rule proposed from an overturned decision, or put it on trial. A kept rule ends every brief written afterwards. A rule on trial ends the briefs of the next trial_issues issues its group starts, and is kept when they merge with no more overturned decisions and review rounds per issue than as many issues before it, else reverted. A rule on trial, or whose trial ended, can still be kept or dropped.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "rule": {"type": "integer", "description": "The rule's number, as status lists it under Rules."},
                "action": {"type": "string", "enum": ["keep", "drop", "trial"]}
            }, "required": ["rule", "action"]}),
        },
        Tool {
            name: "refine",
            description: "A person's: change an issue's title, which is written to its tracker first, and the checks the person holds it to, and send it to a refiner now. checks replaces the person's checks; an empty list removes them all, and leaving it out keeps them. Each check is a done_when and, if named, a proven_by. send hands it to a refiner at once: a new issue is taken for refining, and a refined one is refined again, stopping its agents at work and dropping its pull requests (left open on the code host) and review rounds. A send is refused once a merge has begun, on a done issue and while the daemon is held. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "title": {"type": "string", "description": "The new title; left out, it stays."},
                "checks": {"type": "array", "items": {"type": "object", "properties": {
                    "done_when": {"type": "string"},
                    "proven_by": {"type": "string"}
                }, "required": ["done_when"]}, "description": "The person's checks, in order."},
                "send": {"type": "boolean", "description": "Send it to a refiner now."}
            }, "required": ["issue"]}),
        },
        Tool {
            name: "read_tracker",
            description: "Ask for the project's tracker to be read now. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": {"type": "string"}}, "required": ["project"]}),
        },
        Tool {
            name: "hold",
            description: "A person's: hold the daemon. No issue is taken for refining and no investigation starts. An issue with nothing merged gets no new agent, fix, review round or merge, and its agents are not reminded; agents at work finish their turn. An issue with a pull request merged still finishes: it merges the rest and is closed. The hold is in the event log, so it outlasts a restart. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {}}),
        },
        Tool {
            name: "pause_project",
            description: "A person's: pause the automatic work of one project. Nothing starts on it by itself; agents at work finish their turn, an issue with a pull request merged finishes, and a person can still start one stage of an issue. Other projects go on. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": {"type": "string"}}, "required": ["project"]}),
        },
        Tool {
            name: "start_project",
            description: "A person's: start the automatic work of a paused project again. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": {"type": "string"}}, "required": ["project"]}),
        },
        Tool {
            name: "resume",
            description: "A person's: lift the hold, so work starts again. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {}}),
        },
        Tool {
            name: "move",
            description: "Person only. Move an open issue to an effective flow stage. Unfinished predecessors are skipped. Returning opens a fresh round. A merge write in flight or a merged pull prevents a move.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "stage": {"type": "string", "description": "An exact name from the issue's moves. The words new and ready also work."}
            }, "required": ["issue", "stage"]}),
        },
        Tool {
            name: "called",
            description: "With a person token, list agent types and first lines or the command result for PROJECT#KEY:N.",
            acts: false,
            schema: json!({"type":"object","properties":{"step":{"type":"string"}},"required":["step"]}),
        },
        Tool {
            name: "points",
            description: "With a person token, list resume point IDs, kinds, times and excerpts for PROJECT#KEY:N.",
            acts: false,
            schema: json!({"type":"object","properties":{"step":{"type":"string"}},"required":["step"]}),
        },
        Tool {
            name: "warm",
            description: "A person's: make the warm session of a project's session stage now, which the stage's agents start as forks of, or with off set to true keep no warm sessions for the project. The view gives each stage's warm session with its state, when it goes cold and its version. Refused from an agent, for a project that keeps none, and while one is being made.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": project_id_field(), "stage": {"type": "string"}, "off": {"type": "boolean"}}, "required": ["project"]}),
        },
        Tool {
            name: "resume_agent",
            description: "A person's: resume an ended agent on its original machine. A session that cannot be resumed starts nothing. Supply at to resume a copy at a listed point.",
            acts: true,
            schema: json!({"type": "object", "properties": {"agent": {"type": "string"}, "at":{"type":"string"}}, "required": ["agent"]}),
        },
        Tool {
            name: "stop",
            description: "A person's: stop one agent. Its terminal is stopped, and the daemon tries again a minute after a stop that fails, listing it under Problems until it works. No agent starts on its issue, whatever the role, until a person runs start on the issue; the issue's other agents carry on, and its merge still runs. Stopping an investigator ends its investigation, and the group's next one waits investigate_every. The stop is in the event log, so it outlasts a restart. Refused from an agent, and for an agent that has ended or is already stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "agent": {"type": "string", "description": "The agent, as status lists it, such as author-3."}
            }, "required": ["agent"]}),
        },
        Tool {
            name: "start",
            description: "A person's: let agents start again on an issue whose agent a person stopped. The next round starts what the issue's stage needs. The stopped agent stays stopped, and a fresh one starts once it has ended. Refused from an agent, and on an issue no person stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {"issue": issue_field()}, "required": ["issue"]}),
        },
        Tool {
            name: "assign",
            description: "A person's: move a running refiner, reviewer or arbiter of the issue's group, now on another issue of the same project, onto an issue whose stage needs that role now (refining; in review with no approval in; with the arbiter with no ruling in). The agent of that role the issue had is unassigned and stopped, the moved agent hears the issue's brief when its turn ends, and the issue it left gets a fresh agent of that role. An author or investigator, an ended agent, a paused issue and a role the stage does not need are refused with the reason. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"issue": issue_field(), "agent": agent_field()}, "required": ["issue", "agent"]}),
        },
        Tool {
            name: "unassign",
            description: "A person's: take a running agent off the issue it works on and stop its session at once. Its commands for the issue are refused from then on; once it has ended the issue gets a fresh agent of that role if its stage still needs one (an author in the issue's own folders). Works on a paused issue too. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"issue": issue_field(), "agent": agent_field()}, "required": ["issue", "agent"]}),
        },
        Tool {
            name: "milestone_run",
            description: "A person's: run a milestone. The loop takes its open issues in the order a person kept them, as many at once as the group allows; until names the last stage in each issue flow that contains it. Other issues can finish. Lifts a pause or a stop. at sets it for a time, hh:mm or yyyy-mm-dd hh:mm in this machine's local time. A hold wins over a run. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": milestone_project_field(), "milestone": milestone_field(), "until": {"type": "string"}, "at": milestone_time_field()}, "required": ["project", "milestone"]}),
        },
        Tool {
            name: "milestone_pause",
            description: "A person's: pause a milestone. Nothing new starts on its issues; agents at work go on. at sets it for a time. Refused from an agent, and for a milestone already paused or stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": milestone_project_field(), "milestone": milestone_field(), "at": milestone_time_field()}, "required": ["project", "milestone"]}),
        },
        Tool {
            name: "milestone_resume",
            description: "A person's: lift a milestone's pause, so it goes on where it was. at sets it for a time. Refused from an agent, and for a milestone that is not paused.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": milestone_project_field(), "milestone": milestone_field(), "at": milestone_time_field()}, "required": ["project", "milestone"]}),
        },
        Tool {
            name: "milestone_stop",
            description: "A person's: stop a milestone. Its open issues wait for a person; agents at work finish their stage and start no next one. at sets it for a time. Refused from an agent, and for a milestone already stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": milestone_project_field(), "milestone": milestone_field(), "at": milestone_time_field()}, "required": ["project", "milestone"]}),
        },
        Tool {
            name: "milestone_cancel",
            description: "A person's: take back the time set for an action on a milestone. Refused from an agent, and when none is set.",
            acts: true,
            schema: json!({"type": "object", "properties": {"project": milestone_project_field(), "milestone": milestone_field(), "action": {"type": "string", "enum": ["run", "resume", "pause", "stop"]}}, "required": ["project", "milestone", "action"]}),
        },
        Tool {
            name: "project",
            description: "A person's: add a project to this machine (add, as temet-work add), take one out (remove: it also leaves every group and area, and its milestone settings go), or change how it is worked (set). The daemon checks the change as it checks a save of the machine file, applies it and writes the file again. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "verb": {"type": "string", "enum": ["add", "remove", "set"]},
                "id": {"type": "string", "description": "The project's id; for add, the folder or repository to add."},
                "authors": {"type": "string", "description": "How many authors at once, or main; for set and add."},
                "path": {"type": "string", "description": "Its checkout on this machine; for set and add."},
                "group": {"type": "string", "description": "For add: the group to put it in."},
                "agent": {"type": "string", "description": "For add: the agent of a group made for it."}
            }, "required": ["verb", "id"]}),
        },
        Tool {
            name: "group",
            description: "A person's: add a group, remove one, or change one (set): the projects it takes, the milestones it works through, the stages it does and the agent its roles run as. The daemon checks the change as it checks a save of the machine file, applies it and writes the file again. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "verb": {"type": "string", "enum": ["add", "remove", "set"]},
                "id": {"type": "string"},
                "name": {"type": "string"},
                "projects": {"type": "array", "items": {"type": "string"}},
                "milestones": {"type": "array", "items": {"type": "string"}, "description": "Empty for every issue."},
                "does": {"type": "array", "items": {"type": "string"}, "description": "refine, author, review, arbitrate, investigate or analyse."},
                "agent": {"type": "string"}
            }, "required": ["verb", "id"]}),
        },
        Tool {
            name: "agent",
            description: "A person's: add an agent (a runtime, a model and an effort), remove one no group names, or change one (set; an empty effort takes it away). The daemon checks the change as it checks a save of the machine file, applies it and writes the file again. Refused from an agent.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "verb": {"type": "string", "enum": ["add", "remove", "set"]},
                "id": {"type": "string"},
                "runtime": {"type": "string"},
                "model": {"type": "string"},
                "effort": {"type": "string"}
            }, "required": ["verb", "id"]}),
        },
        Tool {
            name: "tracker",
            description: "An issue's labels, milestone and version on its tracker, its writes not confirmed yet, and the labels and open milestones it can take. As JSON.",
            acts: false,
            schema: json!({"type": "object", "properties": {"issue": issue_field()}, "required": ["issue"]}),
        },
        Tool {
            name: "label",
            description: "Add labels its repository has to an issue, keeping the labels it has. A person's, or a scheduled session's whose schedule allows labels. expect is the version tracker gave; an issue changed since is refused.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "labels": {"type": "array", "items": {"type": "string"}},
                "expect": {"type": "string"}
            }, "required": ["issue", "labels"]}),
        },
        Tool {
            name: "assign_milestone",
            description: "Put an issue that has no milestone in an open one, by its number on the tracker. It changes no workflow stage. A person's, or a scheduled session's whose schedule allows milestone. expect is the version tracker gave.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "milestone": {"type": "integer", "minimum": 1},
                "expect": {"type": "string"}
            }, "required": ["issue", "milestone"]}),
        },
        Tool {
            name: "file",
            description: "An investigator can file an issue in a project or area its group covers. A refiner can file a piece in the same project with part_of naming the issue it is refining. A piece defaults to the parent's milestone. An investigator's issue defaults to the group's last milestone. If the group lists milestones, the new issue must have one of them. Each issue in depends_on is linked in the tracker as blocking the new one, once it is filed, or, for a tracker that does not link issues, named on a Depends on line at the end of the body; a link the tracker does not make is said in the reply with the depend that retries it, and the issue stays filed. The reply names the new issue, so a later one can depend on it.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "project": {"type": "string", "description": "The project or area id, as the investigator's brief lists it."},
                "title": {"type": "string"},
                "body": {"type": "string", "description": "What to change and what done means."},
                "milestone": {"type": "string", "description": "A milestone the group takes. Defaults to the parent's milestone for a piece and the group's last milestone for an investigator."},
                "depends_on": {"type": "array", "items": issue_field(), "description": "The issues it waits for, each as project#key, such as the id an earlier file's reply named."},
                "part_of": issue_field()
            }, "required": ["project", "title", "body"]}),
        },
        Tool {
            name: "depend",
            description: "Link an issue in its tracker as blocked by each issue in on. A link holds the issue's author start until the issues it waits for are done, and changes nothing once its author has started. The issue's own data has the links at once. A person's, the refiner's or author's working on that issue, or the running investigator's that filed it; refused from any other agent, on a done issue, on the issue itself, and for an issue in no configured project or area. A tracker that cannot link issues says so.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "on": {"type": "array", "items": issue_field(), "description": "The issues it waits for, each as project#key."}
            }, "required": ["issue", "on"]}),
        },
        Tool {
            name: "investigated",
            description: "An investigator's: its group's investigation is done. Its session is then stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "group": {"type": "string", "description": "The group's id."}
            }, "required": ["group"]}),
        },
        Tool {
            name: "offer",
            description: "An analyst's: offers one change to try for its analysis's score group, with the working-set cases it expects to fix and to break. The change is pieces (instruction files to add, replace or withhold), an agent (runtime, model, effort), code (filed as an issue) or a lesson for mike. Pieces and agents are replayed on the working set, then once on the holdout, before any live work sees them.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "project": {"type": "string", "description": "The project it is for."},
                "role": {"type": "string", "enum": ["refiner", "author", "reviewer", "arbiter", "investigator"], "description": "The role the change applies to."},
                "pattern": {"type": "string", "description": "The pattern in the scores the change answers."},
                "change": {"type": "object", "description": "The change, with kind pieces (pieces: each with place config, work or brief, path, action add, replace or withhold, and text), agent (runtime, model, effort), code (title, text) or lesson (lesson_kind, text)."},
                "expects_fix": {"type": "array", "items": {"type": "string"}, "description": "The working-set cases it expects to fix, by key."},
                "expects_break": {"type": "array", "items": {"type": "string"}, "description": "The working-set cases it expects to break, by key."}
            }, "required": ["project", "role", "pattern", "change"]}),
        },
        Tool {
            name: "analysed",
            description: "An analyst's: its group's analysis is done. Its session is then stopped.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "group": {"type": "string", "description": "The group's id."}
            }, "required": ["group"]}),
        },
        Tool {
            name: "offerings",
            description: "The changes the analyst offered, each with where it stands: its replays on the working set and the holdout, its live experiment, the issue it was filed as or the lesson mike took, and why it stopped.",
            acts: false,
            schema: json!({"type": "object", "properties": {}}),
        },
        Tool {
            name: "offering_overturn",
            description: "A person's: overturns an offering's step at a gate: offer withdraws it, working or holdout overturns that replay's judgement. A reason is required.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "id": {"type": "integer", "description": "The offering's number, as offerings lists it."},
                "gate": {"type": "string", "enum": ["offer", "working", "holdout"]},
                "reason": {"type": "string"}
            }, "required": ["id", "gate", "reason"]}),
        },
        Tool {
            name: "steps",
            description: "An issue's steps, or with project instead every step of that project's issues (with open, only those that still run), as JSON.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "issue": issue_field(),
                "project": {"type": "string", "description": "Instead of an issue, every step of this project's issues."},
                "before": {"type": "integer", "minimum": 0, "maximum": 4294967295_u32, "description": "The last twenty steps below this number on one issue."},
                "open": {"type": "boolean", "description": "Only the steps that still run."}
            }}),
        },
        Tool {
            name: "text",
            description: "The text kept under a key in a project, such as a step's brief, as JSON.",
            acts: false,
            schema: json!({"type": "object", "properties": {
                "project": {"type": "string"},
                "key": {"type": "string"}
            }, "required": ["project", "key"]}),
        },
        Tool {
            name: "set",
            description: "Gives a setting a value at one level, for one role or for every role. A refiner may set task-level values of the issue it is refining, where its model is the author's only; a wider level is a person's.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "target": target_field(), "role": role_field(),
                "key": {"type": "string", "description": "The setting, such as model or merge."},
                "value": {"type": "string", "description": "The value, as typed on the command line."}
            }, "required": ["target", "key", "value"]}),
        },
        Tool {
            name: "unset",
            description: "Removes a setting's value at one level, so the next level answers.",
            acts: true,
            schema: json!({"type": "object", "properties": {
                "target": target_field(), "role": role_field(), "key": {"type": "string"}
            }, "required": ["target", "key"]}),
        },
    ]
}

fn text(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| format!("{key} is missing"))
}

fn number(args: &Value, key: &str) -> Result<u64, String> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{key} is missing or not a whole number"))
}

fn peer_number(args: &Value, key: &str) -> Result<u32, String> {
    u32::try_from(number(args, key)?)
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("{key} must be a positive question number"))
}

/// The whole numbers in the list `key`, or none when it is left out.
fn numbers(args: &Value, key: &str) -> Result<Vec<usize>, String> {
    let Some(list) = args.get(key) else {
        return Ok(Vec::new());
    };
    list.as_array()
        .ok_or_else(|| format!("{key} is a list of numbers"))?
        .iter()
        .map(|n| {
            n.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| format!("{key} holds whole numbers counted from 1, not {n}"))
        })
        .collect()
}

/// The text `key` holds, when given and not empty.
fn maybe(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn issue(args: &Value) -> Result<IssueId, String> {
    let s = text(args, "issue")?;
    IssueId::parse(&s).ok_or_else(|| format!("{s} is not an issue; write project#key"))
}

/// The issues listed under `key`, each as project#key; none when it is left out.
fn issues(args: &Value, key: &str) -> Result<Vec<IssueId>, String> {
    let Some(list) = args.get(key) else {
        return Ok(Vec::new());
    };
    list.as_array()
        .ok_or_else(|| format!("{key} is a list of issues"))?
        .iter()
        .map(|i| {
            i.as_str()
                .and_then(IssueId::parse)
                .ok_or_else(|| format!("{i} in {key} is not an issue; write project#key"))
        })
        .collect()
}

/// The command a tool call asks for.
fn command(name: &str, args: &Value) -> Result<Command, String> {
    let mut command = match name {
        "status" => Command::Status,
        "issue" => Command::Issue {
            json: args.get("json").and_then(Value::as_bool).unwrap_or(false),
            issue: issue(args)?,
        },
        "closed" => Command::Closed {
            group: temet_work_core::ids::GroupId::new(text(args, "group")?),
        },
        "notes" => Command::Notes {
            issue: maybe(args, "issue")
                .map(|s| {
                    IssueId::parse(&s)
                        .ok_or_else(|| format!("{s} is not an issue; write project#key"))
                })
                .transpose()?,
            kind: maybe(args, "kind"),
            stage: maybe(args, "stage"),
            search: maybe(args, "search"),
            project: maybe(args, "project").map(temet_work_core::ids::ProjectId::new),
            after: maybe(args, "after"),
        },
        "schedules" | "schedule_test" | "schedule_match" | "schedule_report"
        | "schedule_gallery" | "schedule_copy" => schedule(name, args)?,
        "thread" | "timeline" => Command::Timeline {
            json: args.get("json").and_then(Value::as_bool).unwrap_or(false),
            before: maybe(args, "before"),
            issue: issue(args)?,
            after: maybe(args, "after"),
        },
        "runs" => Command::Runs {
            issue: issue(args)?,
        },
        "scores" => Command::Scores {
            by: Some(
                maybe(args, "by")
                    .map(|b| temet_work_core::scores::By::parse(&b))
                    .transpose()?
                    .unwrap_or_default(),
            ),
            since: maybe(args, "since"),
        },
        "experiments" => Command::Experiments,
        "decisions" => Command::Decisions {
            issue: issue(args)?,
            after: maybe(args, "after"),
        },
        "note" => Command::Note {
            issue: issue(args)?,
            id: crate::cli::fresh_id()?,
            kind: text(args, "kind")?,
            text: text(args, "text")?,
            replaces: maybe(args, "replaces"),
            step: match args.get("step").filter(|v| !v.is_null()) {
                None => None,
                Some(v) => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(
                    || format!("step is the number of a step of the issue, not {v}"),
                )?),
            },
        },
        "screen" => Command::Screen {
            agent: AgentId::new(text(args, "agent")?),
        },
        "change" => Command::Change {
            json: args.get("json").and_then(Value::as_bool).unwrap_or(false),
            issue: issue(args)?,
            project: args
                .get("project")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(ProjectId::new),
            by_commit: args.get("by_commit").and_then(Value::as_bool) == Some(true),
            hide: Vec::new(),
        },
        "project_of" => Command::ProjectOf {
            machine: MachineId::new(text(args, "machine")?),
            path: text(args, "path")?,
        },
        "offers" => Command::Offers {
            project: ProjectId::new(text(args, "project")?),
            hide: Vec::new(),
        },
        "docs" => Command::Docs {
            project: ProjectId::new(text(args, "project")?),
        },
        "sessions" => Command::Sessions {
            project: ProjectId::new(text(args, "project")?),
        },
        "show" if args.get("on").is_some() && args.get("at").is_some() => {
            return Err("show takes either on or at".into());
        }
        "show" => Command::Show {
            on: if args.get("on").is_some() {
                let machine = text(args, "on")?;
                if machine.trim().is_empty() || text(args, "path")?.is_empty() {
                    return Err("show on needs a machine and a path".into());
                }
                Some(MachineId::new(machine))
            } else {
                None
            },
            project: ProjectId::new(text(args, "project")?),
            path: args
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            at: at(args),
        },
        "search" if args.get("words").is_some() => {
            return Err("the search tool takes a code pattern only".into());
        }
        "search" => Command::Search {
            project: ProjectId::new(text(args, "project")?),
            pattern: text(args, "pattern")?,
            at: at(args),
            hide: Vec::new(),
        },
        "code" => Command::code(
            ProjectId::new(text(args, "project")?),
            text(args, "query")?,
            args.get("callers")
                .map(|v| v.as_bool().ok_or("callers must be a boolean"))
                .transpose()?
                .unwrap_or(false),
            args.get("at").map(|_| text(args, "at")).transpose()?,
        )?,
        "ci" => Command::Ci {
            json: args.get("json").and_then(Value::as_bool).unwrap_or(false),
            issue: issue(args)?,
        },
        "plan" => Command::Plan {
            issue: issue(args)?,
            plan: Plan {
                repos: args
                    .get("repos")
                    .and_then(Value::as_array)
                    .map(|r| {
                        r.iter()
                            .filter_map(Value::as_str)
                            .map(temet_work_core::ids::ProjectId::new)
                            .collect()
                    })
                    .unwrap_or_default(),
                settings: args
                    .get("settings")
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .map(|(k, v)| Ok((k.clone(), setting(v)?)))
                            .collect::<Result<_, String>>()
                    })
                    .transpose()?
                    .unwrap_or_default(),
                checks: args
                    .get("checks")
                    .and_then(Value::as_array)
                    .ok_or("checks is missing")?
                    .iter()
                    .map(|c| {
                        Ok(Check {
                            done_when: text(c, "done_when")?,
                            proven_by: text(c, "proven_by")?,
                            state: None,
                        })
                    })
                    .collect::<Result<_, String>>()?,
                ..serde_json::from_value::<Plan>(json!({
                    "checks": [],
                    "labels": args.get("labels").cloned().unwrap_or_else(|| json!([])),
                    "functions": args.get("functions").cloned().unwrap_or_else(|| json!([])),
                    "depends_on": args.get("depends_on").cloned().unwrap_or_else(|| json!([])),
                    "change": args.get("change"),
                    "finding": args.get("finding")
                }))
                .map_err(|e| e.to_string())?
            },
        },
        "ready" => Command::Ready {
            issue: issue(args)?,
            pull: args.get("pull").and_then(Value::as_str).map(String::from),
            pulls: args
                .get("pulls")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(repo, n)| {
                            n.as_str()
                                .map(String::from)
                                .or_else(|| n.as_u64().map(|n| n.to_string()))
                                .map(|n| (ProjectId::new(repo.as_str()), n))
                                .ok_or_else(|| format!("pulls.{repo} is not a pull request number"))
                        })
                        .collect::<Result<_, String>>()
                })
                .transpose()?
                .unwrap_or_default(),
            replies: args
                .get("replies")
                .and_then(Value::as_array)
                .map(|r| {
                    r.iter()
                        .map(|t| {
                            t.as_str()
                                .map(String::from)
                                .ok_or_else(|| "each reply is text".to_string())
                        })
                        .collect::<Result<_, String>>()
                })
                .transpose()?
                .unwrap_or_default(),
        },
        "review" => Command::Review {
            issue: issue(args)?,
            verdict: match text(args, "verdict")?.as_str() {
                "approve" => Verdict::Approve,
                "block" => Verdict::Block {
                    points: args
                        .get("points")
                        .and_then(Value::as_array)
                        .map(|p| {
                            p.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                },
                other => return Err(format!("verdict is approve or block, not {other}")),
            },
            failed: numbers(args, "failed_checks")?,
            open: numbers(args, "open_points")?,
        },
        "rule" => {
            let question = match args.get("question") {
                Some(_) => Some(
                    u32::try_from(number(args, "question")?)
                        .map_err(|_| "question is too large".to_string())?,
                ),
                None => None,
            };
            Command::Rule {
                issue: issue(args)?,
                approve: match (question, args.get("approve").and_then(Value::as_bool)) {
                    (_, Some(approve)) => approve,
                    (Some(_), None) => false,
                    (None, None) => return Err("approve is missing".into()),
                },
                reason: text(args, "reason")?,
                question,
            }
        }
        "arbitrate" => Command::Arbitrate {
            issue: issue(args)?,
            text: text(args, "text")?,
            options: args
                .get("options")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|o| {
                            o.as_str()
                                .map(String::from)
                                .ok_or_else(|| "each option is text".to_string())
                        })
                        .collect::<Result<_, String>>()
                })
                .transpose()?
                .unwrap_or_default(),
        },
        "choose" => {
            let given = |key: &str| {
                args.get(key)
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_default()
            };
            Command::Choose {
                issue: issue(args)?,
                question: given("question"),
                options: args
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .map(|o| {
                                o.as_str()
                                    .map(String::from)
                                    .ok_or_else(|| "each option is text".to_string())
                            })
                            .collect::<Result<_, String>>()
                    })
                    .transpose()?
                    .unwrap_or_default(),
                took: given("took"),
                why: given("why"),
                cost: args.get("cost").and_then(Value::as_str).map(String::from),
            }
        }
        "ask" => Command::Ask {
            issue: issue(args)?,
            role: text(args, "role")?,
            text: text(args, "text")?,
        },
        "answer" => Command::Answer {
            issue: issue(args)?,
            question: peer_number(args, "question")?,
            text: text(args, "text")?,
        },
        "questions" => Command::Questions {
            issue: issue(args)?,
            before: args
                .get("before")
                .map(|_| peer_number(args, "before"))
                .transpose()?,
        },
        "tell" => {
            let given = |key: &str| {
                args.get(key)
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_default()
            };
            Command::Tell {
                issue: issue(args)?,
                role: given("role"),
                text: given("text"),
            }
        }
        "overturn" => Command::Overturn {
            decision: DecisionId(number(args, "decision")?),
            option: usize::try_from(number(args, "option")?)
                .map_err(|_| "option is too large".to_string())?,
            reason: text(args, "reason")?,
        },
        "move" => Command::Move {
            guard: Default::default(),
            issue: issue(args)?,
            stage: text(args, "stage")?,
        },
        "proposal" => {
            let rule = RuleId(number(args, "rule")?);
            match text(args, "action")?.as_str() {
                "keep" => Command::Proposal { rule, keep: true },
                "drop" => Command::Proposal { rule, keep: false },
                "trial" => Command::Trial { rule },
                other => return Err(format!("action is keep, drop or trial, not {other}")),
            }
        }
        "settings" => Command::Settings {
            json: args.get("json").and_then(Value::as_bool).unwrap_or(false),
            target: target(args)?,
            role: role(args)?,
        },
        "set" => Command::Set {
            guard: Default::default(),
            target: target(args)?,
            role: role(args)?,
            key: text(args, "key")?,
            value: text(args, "value")?,
        },
        "unset" => Command::Unset {
            guard: Default::default(),
            target: target(args)?,
            role: role(args)?,
            key: text(args, "key")?,
        },
        "file" => Command::File {
            labels: Vec::new(),
            part_of: args
                .get("part_of")
                .map(|v| issue(&json!({"issue": v})))
                .transpose()?,
            project: ProjectId::new(text(args, "project")?),
            title: text(args, "title")?,
            body: text(args, "body")?,
            milestone: args
                .get("milestone")
                .and_then(Value::as_str)
                .map(String::from),
            depends_on: issues(args, "depends_on")?,
        },
        "depend" => Command::Depend {
            issue: issue(args)?,
            on: issues(args, "on")?,
        },
        "investigated" => Command::Investigated {
            group: temet_work_core::ids::GroupId::new(text(args, "group")?),
        },
        "offer" => Command::Offer {
            offer: Box::new(crate::cli::offer(args.clone())?),
        },
        "analysed" => Command::Analysed {
            group: temet_work_core::ids::GroupId::new(text(args, "group")?),
        },
        "offerings" => Command::Offerings,
        "offering_overturn" => Command::OverturnOffering {
            id: temet_work_core::ids::OfferingId(number(args, "id")?),
            gate: temet_work_core::offering::Gate::parse(&text(args, "gate")?)?,
            reason: text(args, "reason")?,
        },
        "steps" => {
            let issue = maybe(args, "issue")
                .map(|s| {
                    IssueId::parse(&s)
                        .ok_or_else(|| format!("{s} is not an issue; write project#key"))
                })
                .transpose()?;
            let project = maybe(args, "project").map(ProjectId::new);
            if issue.is_some() == project.is_some() {
                return Err("steps takes an issue or a project, one of them".into());
            }
            let before = args
                .get("before")
                .map(|v| {
                    v.as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or("before needs a step number")
                })
                .transpose()?;
            if before.is_some() && issue.is_none() {
                return Err("before needs one issue".into());
            }
            Command::Steps {
                before,
                issue,
                project,
                open: args.get("open").and_then(Value::as_bool) == Some(true),
            }
        }
        "text" => Command::Text {
            project: ProjectId::new(text(args, "project")?),
            key: text(args, "key")?,
        },
        "refine" => Command::Refine {
            issue: issue(args)?,
            title: args.get("title").and_then(Value::as_str).map(String::from),
            checks: args
                .get("checks")
                .map(|list| {
                    list.as_array()
                        .ok_or("checks is a list")?
                        .iter()
                        .map(|c| {
                            let field = |key: &str| c.get(key).and_then(Value::as_str);
                            let done_when =
                                field("done_when").ok_or("each check has a done_when")?;
                            Ok(temet_work_core::model::Check::new(
                                done_when,
                                field("proven_by").unwrap_or_default(),
                            ))
                        })
                        .collect::<Result<_, &str>>()
                })
                .transpose()?,
            send: args.get("send").and_then(Value::as_bool).unwrap_or(false),
        },
        "read_tracker" => Command::ReadTracker {
            project: ProjectId::new(text(args, "project")?),
        },
        "hold" => Command::Hold,
        "pause_project" => Command::PauseProject {
            project: ProjectId::new(text(args, "project")?),
        },
        "start_project" => Command::StartProject {
            project: ProjectId::new(text(args, "project")?),
        },
        "resume" => Command::Resume,
        "project" | "group" | "agent" => machine(name, args)?,
        name if name.starts_with("milestone_") => milestone(&name["milestone_".len()..], args)?,
        "called" => Command::Called {
            step: text(args, "step")?.parse()?,
        },
        "points" => Command::Points {
            step: text(args, "step")?.parse()?,
        },
        "warm" => {
            let project = ProjectId::new(text(args, "project")?);
            let off = args.get("off").and_then(Value::as_bool).unwrap_or(false);
            match (off, args.get("stage").filter(|v| !v.is_null())) {
                (true, None) => Command::Set {
                    guard: Default::default(),
                    target: Target::Id(project.0),
                    role: None,
                    key: temet_work_core::warm::WARM.into(),
                    value: "false".into(),
                },
                (false, Some(_)) => Command::Warm {
                    project,
                    stage: text(args, "stage")?,
                    guard: Default::default(),
                },
                _ => return Err("warm takes a stage, or off set to true".into()),
            }
        }
        "resume_agent" => Command::ResumeAgent {
            at: args.get("at").map(|_| text(args, "at")).transpose()?,
            agent: AgentId::new(text(args, "agent")?),
        },
        "stop" => Command::Stop {
            agent: AgentId::new(text(args, "agent")?),
        },
        "start" => Command::Start {
            issue: issue(args)?,
        },
        "assign" => Command::Assign {
            issue: issue(args)?,
            agent: AgentId::new(text(args, "agent")?),
        },
        "unassign" => Command::Unassign {
            issue: issue(args)?,
            agent: AgentId::new(text(args, "agent")?),
        },
        other => return Err(format!("no tool {other}")),
    };
    if command.version_target().is_some() {
        let expect = args
            .get("expect")
            .filter(|value| !value.is_null())
            .map(|value| serde_json::from_value(value.clone()).map_err(|e| format!("expect: {e}")))
            .transpose()?;
        command.set_guard(temet_work_core::version::Guard {
            expect,
            force: false,
        })?;
    }
    Ok(command)
}

fn result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn tool_text(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// Answers one message, for the agent `by` with `secret`, or a person with `person`;
/// `send` passes a request to the daemon. A notification gets no answer.
pub fn handle(
    msg: &Value,
    level: Level,
    by: Option<&str>,
    secret: Option<&str>,
    person: Option<&str>,
    send: &mut dyn FnMut(&Request) -> Result<Reply, String>,
) -> Option<Value> {
    let id = msg.get("id")?;
    let method = msg
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL);
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "temet-work", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "temet-work runs issues through refine, work, review and merge. Read the state with status and issue, look into an agent's terminal with screen, and report your step done with the tool your brief names."
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => {
            let listed: Vec<Value> = tools()
                .into_iter()
                .filter(|t| !t.acts || level == Level::Act)
                .map(|mut t| {
                    if t.acts {
                        t.schema["properties"]["client_id"] = json!({"type": "string"});
                    }
                    if matches!(t.name, "set" | "unset" | "move")
                        || t.name.starts_with("milestone_")
                    {
                        t.schema["properties"]["expect"] = json!({"type": ["string", "integer"]});
                    }
                    json!({"name": t.name, "description": t.description, "inputSchema": t.schema})
                })
                .collect();
            result(id, json!({"tools": listed}))
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let acts = tools().iter().any(|t| t.name == name && t.acts);
            if acts && level != Level::Act {
                return Some(result(
                    id,
                    tool_text(
                        format!("{name} changes work; this server is read only"),
                        true,
                    ),
                ));
            }
            let labels = crate::labels::Ask::tool(name, &args).transpose();
            let read = |ask: &Option<crate::labels::Ask>| match ask {
                Some(ask) => Ok(ask.read()),
                None => command(name, &args),
            };
            let reply = labels
                .and_then(|ask| read(&ask).map(|c| (ask, c)))
                .and_then(|(ask, command)| {
                    let request = Request {
                        client_id: args
                            .get("client_id")
                            .and_then(Value::as_str)
                            .map(String::from),
                        by: by.filter(|b| !b.is_empty()).map(AgentId::new),
                        secret: secret.filter(|s| !s.is_empty()).map(String::from),
                        person: person.filter(|s| !s.is_empty()).map(String::from),
                        relayed: false,
                        read_only: level == Level::Read,
                        command,
                    };
                    match ask {
                        Some(ask) => ask.run(&request, send, &mut crate::labels::pause),
                        None => crate::socket::send_prepared(&request, send),
                    }
                });
            result(
                id,
                match reply {
                    Ok(Reply::Done { text } | Reply::Applied { text, .. }) => {
                        tool_text(text, false)
                    }
                    Ok(Reply::Refused { why, conflict }) => tool_text(
                        format!(
                            "refused: {}",
                            crate::socket::refusal_text(&why, conflict.as_ref())
                        ),
                        true,
                    ),
                    Ok(Reply::View { view }) => tool_text(json!(view).to_string(), false),
                    Ok(
                        reply @ (Reply::Repo { .. }
                        | Reply::Pull { .. }
                        | Reply::Write { .. }
                        | Reply::Workflow { .. }
                        | Reply::Steps { .. }
                        | Reply::StepSession { .. }
                        | Reply::Runs { .. }
                        | Reply::Notes { .. }
                        | Reply::Records { .. }
                        | Reply::Text { .. }
                        | Reply::Leases { .. }
                        | Reply::Heard { .. }
                        | Reply::Changed { .. }
                        | Reply::Version { .. }
                        | Reply::RepositoryChange { .. }
                        | Reply::Progress { .. }
                        | Reply::Health { .. }),
                    ) => tool_text(json!(reply).to_string(), false),
                    Err(e) => tool_text(e, true),
                },
            )
        }
        other => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("no method {other}")}})
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(level: Level, name: &str, args: Value, sent: &mut Vec<Request>) -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}});
        let mut send = |r: &Request| {
            sent.push(r.clone());
            match r.command {
                Command::Version { .. } => Ok(Reply::Version {
                    version: temet_work_core::version::Version::Revision(4),
                }),
                _ => Ok(Reply::Done { text: "ok".into() }),
            }
        };
        handle(
            &msg,
            level,
            Some("reviewer-1"),
            Some("reviewer-secret"),
            None,
            &mut send,
        )
        .expect("an answer")
    }

    fn names(level: Level) -> Vec<String> {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let mut send = |_: &Request| Err("not called".to_string());
        let answer = handle(&msg, level, None, None, None, &mut send).expect("an answer");
        answer["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|t| t["name"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    #[test]
    fn every_tool_becomes_the_request_the_command_line_sends_at_its_level() {
        std::thread::scope(|lanes| {
            lanes.spawn(|| cases![each_act_tool_becomes_the_request_the_command_line_sends]);
            lanes.spawn(|| {
                cases![
                    each_level_offers_only_its_tools_and_the_server_answers_its_protocol,
                    each_read_tool_sends_the_command_the_command_line_sends,
                    project_reads_match_cli_and_mcp,
                    step_session_commands,
                    peer_question_commands,
                ];
            });
        });
    }

    fn each_level_offers_only_its_tools_and_the_server_answers_its_protocol() {
        cases![
            the_read_level_lists_only_the_views_and_the_reads_of_code,
            a_command_above_the_level_is_refused_and_not_sent,
            set_and_unset_are_offered_only_at_the_act_level,
            choose_is_offered_at_act_becomes_the_command_lines_choice_and_is_refused_at_read,
            a_plan_is_structured_not_yaml,
            a_plan_may_carry_task_level_settings,
            the_plan_tool_says_a_model_is_the_authors,
            initialize_answers_and_a_notification_gets_nothing,
        ];
    }

    fn each_read_tool_sends_the_command_the_command_line_sends() {
        cases![
            experiments_is_a_read_that_sends_the_experiments_command,
            the_analysts_tools_and_the_step_and_text_reads_send_their_commands,
            scores_is_a_read_with_its_grouping_and_start_day,
            thread_is_available_as_a_read_and_sends_the_existing_history_command,
            change_show_search_and_ci_become_the_command_lines_reads_at_the_read_level,
            the_schedule_reads_become_the_command_lines_and_no_tool_changes_a_schedule,
        ];
    }

    fn the_schedule_reads_become_the_command_lines_and_no_tool_changes_a_schedule() {
        for (line, name, args) in [
            ("schedule watch", "schedules", json!({})),
            (
                "schedule watch test triage --event opened number=12",
                "schedule_test",
                json!({"name":"triage","event":{"kind":"opened","number":12}}),
            ),
            (
                "schedule watch match opened number 1*",
                "schedule_match",
                json!({"kind":"opened","key":"number","pattern":"1*"}),
            ),
            (
                r#"schedule watch match opened number ["1*","!12"]"#,
                "schedule_match",
                json!({"kind":"opened","key":"number","pattern":["1*","!12"]}),
            ),
            (
                "schedule watch report bells 4",
                "schedule_report",
                json!({"name":"bells","run":4}),
            ),
            ("schedule watch gallery", "schedule_gallery", json!({})),
            (
                "schedule watch copy triage",
                "schedule_copy",
                json!({"name":"triage"}),
            ),
        ] {
            let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
            let wanted = crate::cli::request(&words, None, |_| panic!()).unwrap();
            let mut args = args;
            args["project"] = json!("watch");
            for level in [Level::Read, Level::Act] {
                let mut sent = Vec::new();
                let answer = call(level, name, args.clone(), &mut sent);
                assert_eq!(answer["result"]["isError"], false, "{name}");
                let [sent] = sent.as_slice() else {
                    panic!("{name} sent {} requests", sent.len());
                };
                assert_eq!(sent.command, wanted.command, "{name}");
            }
        }
        for (name, args) in [
            ("schedule_run", json!({"project":"watch","name":"bells"})),
            ("schedule_off", json!({"project":"watch","name":"bells"})),
            ("schedule_add", json!({"project":"watch","name":"triage"})),
            ("schedule_report", json!({"project":"watch","name":"bells"})),
            (
                "schedule_match",
                json!({"project":"watch","kind":"rung","key":"number","pattern":"1"}),
            ),
        ] {
            let mut sent = Vec::new();
            let answer = call(Level::Act, name, args, &mut sent);
            assert_eq!(answer["result"]["isError"], true, "{name}");
            assert!(sent.is_empty(), "{name}");
        }
    }

    fn each_act_tool_becomes_the_request_the_command_line_sends() {
        cases![
            a_review_becomes_the_same_request_the_command_line_sends,
            ready_takes_the_pull_request_of_each_repository,
            overturn_and_proposal_become_the_same_requests_the_command_line_sends,
            move_is_offered_at_act_only_and_becomes_the_command_lines,
            refine_is_offered_at_act_only_and_becomes_the_command_lines,
            hold_and_resume_are_offered_at_act_only_and_become_the_command_lines,
            the_machine_tools_are_offered_at_act_only_and_become_the_command_lines,
            the_milestone_tools_are_offered_at_act_only_and_become_the_command_lines,
            stop_and_start_are_offered_at_act_only_and_become_the_command_lines,
            assign_and_unassign_are_offered_at_act_only_and_become_the_command_lines,
            file_and_investigated_become_the_same_requests_the_command_line_sends,
            depend_acts_and_becomes_the_same_request_the_command_line_sends,
            closed_becomes_the_same_request_the_command_line_sends,
            tell_is_an_act_tool_and_preserves_the_sender_and_message,
            settings_set_and_unset_become_the_commands_the_command_line_sends,
        ];
    }

    fn project_reads_match_cli_and_mcp() {
        for (words, args) in [
            (vec!["docs", "watch"], json!({"project":"watch"})),
            (vec!["sessions", "watch"], json!({"project":"watch"})),
            (
                vec!["show", "watch", "CLAUDE.md", "--on", "ankh"],
                json!({"project":"watch","path":"CLAUDE.md","on":"ankh"}),
            ),
        ] {
            let name = words[0];
            let line = words.into_iter().map(str::to_owned).collect::<Vec<_>>();
            let cli = crate::cli::request(&line, None, |_| panic!()).unwrap();
            assert!(
                cli.command.person_only() && cli.command.read_by_a_part() && !cli.command.changes()
            );
            assert_eq!(serde_json::to_value(&cli.command).unwrap()["command"], name);
            let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
            let mut calls = 0;
            handle(
                &msg,
                Level::Read,
                None,
                None,
                Some("watch-token"),
                &mut |r| {
                    calls += 1;
                    assert_eq!(r.command, cli.command);
                    assert_eq!(r.person.as_deref(), Some("watch-token"));
                    Ok(Reply::Done { text: "ok".into() })
                },
            )
            .unwrap();
            assert_eq!(calls, 1, "{name}");
        }
        assert!(
            command(
                "show",
                &json!({"project":"watch","path":"CLAUDE.md","on":"ankh","at":"abc"})
            )
            .is_err()
        );
        assert!(
            crate::cli::request(
                &["show", "watch", "CLAUDE.md", "--on", "ankh", "--at", "abc"].map(str::to_owned),
                None,
                |_| panic!()
            )
            .is_err()
        );
    }

    fn the_read_level_lists_only_the_views_and_the_reads_of_code() {
        let mut read = names(Level::Read);
        read.sort();
        assert_eq!(
            read,
            [
                "called",
                "change",
                "ci",
                "closed",
                "code",
                "decisions",
                "docs",
                "experiments",
                "issue",
                "notes",
                "offerings",
                "offers",
                "points",
                "project_of",
                "questions",
                "runs",
                "schedule_copy",
                "schedule_gallery",
                "schedule_match",
                "schedule_report",
                "schedule_test",
                "schedules",
                "scores",
                "screen",
                "search",
                "sessions",
                "settings",
                "show",
                "status",
                "steps",
                "text",
                "thread",
                "timeline",
                "tracker"
            ]
        );
        let act = names(Level::Act);
        assert_eq!(act.len(), 77);
        assert_eq!(act.iter().filter(|n| n.contains("schedule")).count(), 6);
        assert!(names(Level::Act).contains(&"note".to_string()));
    }

    fn experiments_is_a_read_that_sends_the_experiments_command() {
        let mut sent = Vec::new();
        call(Level::Read, "experiments", json!({}), &mut sent);
        assert_eq!(
            sent.iter().map(|r| r.command.clone()).collect::<Vec<_>>(),
            [Command::Experiments]
        );
    }

    fn the_analysts_tools_and_the_step_and_text_reads_send_their_commands() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "offer",
            json!({"project": "ankh", "role": "author", "pattern": "authors miss the rota's edge cases",
                   "change": {"kind": "agent", "model": "opus"}, "expects_fix": ["7"]}),
            &mut sent,
        );
        call(Level::Act, "analysed", json!({"group": "watch"}), &mut sent);
        call(Level::Read, "offerings", json!({}), &mut sent);
        call(
            Level::Act,
            "offering_overturn",
            json!({"id": 3, "gate": "working", "reason": "the replay ran on the wrong clock"}),
            &mut sent,
        );
        call(
            Level::Read,
            "steps",
            json!({"project": "ankh", "open": true}),
            &mut sent,
        );
        call(
            Level::Read,
            "text",
            json!({"project": "ankh", "key": "step/6/1/gathered"}),
            &mut sent,
        );
        assert_eq!(
            sent.iter().map(|r| r.command.clone()).collect::<Vec<_>>(),
            [
                Command::Offer {
                    offer: Box::new(temet_work_core::offering::Offer {
                        project: ProjectId::new("ankh"),
                        role: temet_work_core::model::Role::Author,
                        pattern: "authors miss the rota's edge cases".into(),
                        change: temet_work_core::offering::Change::Agent {
                            runtime: None,
                            model: Some("opus".into()),
                            effort: None,
                        },
                        expects_fix: vec!["7".into()],
                        expects_break: Vec::new(),
                    }),
                },
                Command::Analysed {
                    group: temet_work_core::ids::GroupId::new("watch"),
                },
                Command::Offerings,
                Command::OverturnOffering {
                    id: temet_work_core::ids::OfferingId(3),
                    gate: temet_work_core::offering::Gate::Working,
                    reason: "the replay ran on the wrong clock".into(),
                },
                Command::Steps {
                    before: None,
                    issue: None,
                    project: Some(ProjectId::new("ankh")),
                    open: true,
                },
                Command::Text {
                    project: ProjectId::new("ankh"),
                    key: "step/6/1/gathered".into(),
                },
            ]
        );
        let mut sent = Vec::new();
        for (name, args) in [
            ("steps", json!({})),
            ("steps", json!({"issue": "ankh#1", "project": "ankh"})),
            (
                "offering_overturn",
                json!({"id": 3, "gate": "tuesday", "reason": "why"}),
            ),
            ("offer", json!({"project": "ankh"})),
        ] {
            let answer = call(Level::Act, name, args, &mut sent);
            assert_eq!(answer["result"]["isError"], true, "{name}");
        }
        assert!(sent.is_empty());
    }

    fn scores_is_a_read_with_its_grouping_and_start_day() {
        let mut sent = Vec::new();
        call(
            Level::Read,
            "scores",
            json!({"by": "brief", "since": "2026-12-01"}),
            &mut sent,
        );
        call(Level::Read, "scores", json!({}), &mut sent);
        assert_eq!(
            sent.iter().map(|r| r.command.clone()).collect::<Vec<_>>(),
            [
                Command::Scores {
                    by: Some(temet_work_core::scores::By::Brief),
                    since: Some("2026-12-01".into()),
                },
                Command::Scores {
                    by: Some(temet_work_core::scores::By::Stage),
                    since: None,
                },
            ]
        );
    }

    fn thread_is_available_as_a_read_and_sends_the_existing_history_command() {
        let mut sent = Vec::new();
        call(
            Level::Read,
            "thread",
            json!({"issue":"watch#12","after":"51"}),
            &mut sent,
        );
        assert_eq!(
            sent[0].command,
            Command::Timeline {
                json: false,
                before: None,
                issue: IssueId::new("watch", "12"),
                after: Some("51".into()),
            }
        );
    }

    fn change_show_search_and_ci_become_the_command_lines_reads_at_the_read_level() {
        let cases = [
            (
                "code",
                json!({"project":"watch","query":"Watch::report"}),
                Command::Code {
                    project: ProjectId::new("watch"),
                    query: "Watch::report".into(),
                    callers: false,
                    at: None,
                    hide: Vec::new(),
                },
            ),
            (
                "code",
                json!({"project":"watch","query":"src/watch.rs:4","callers":true,"at":"deaf"}),
                Command::Code {
                    project: ProjectId::new("watch"),
                    query: "src/watch.rs:4".into(),
                    callers: true,
                    at: Some("deaf".into()),
                    hide: Vec::new(),
                },
            ),
            (
                "runs",
                json!({"issue": "watch#12"}),
                Command::Runs {
                    issue: IssueId::new("watch", "12"),
                },
            ),
            (
                "change",
                json!({"issue": "city#12", "project": "guild", "by_commit": true}),
                Command::Change {
                    json: false,
                    issue: IssueId::new("city", "12"),
                    project: Some(ProjectId::new("guild")),
                    by_commit: true,
                    hide: Vec::new(),
                },
            ),
            (
                "change",
                json!({"issue": "watch#12"}),
                Command::Change {
                    json: false,
                    issue: IssueId::new("watch", "12"),
                    project: None,
                    by_commit: false,
                    hide: Vec::new(),
                },
            ),
            (
                "show",
                json!({"project": "watch", "path": "src/rota.rs", "at": "watch#12"}),
                Command::Show {
                    on: None,
                    project: ProjectId::new("watch"),
                    path: "src/rota.rs".into(),
                    at: Some(At::Issue(IssueId::new("watch", "12"))),
                },
            ),
            (
                "show",
                json!({"project": "watch"}),
                Command::Show {
                    on: None,
                    project: ProjectId::new("watch"),
                    path: String::new(),
                    at: None,
                },
            ),
            (
                "search",
                json!({"project": "watch", "pattern": "fn rota", "at": "1a2b3c4d"}),
                Command::Search {
                    project: ProjectId::new("watch"),
                    pattern: "fn rota".into(),
                    at: Some(At::Commit("1a2b3c4d".into())),
                    hide: Vec::new(),
                },
            ),
            (
                "ci",
                json!({"issue": "watch#12"}),
                Command::Ci {
                    json: false,
                    issue: IssueId::new("watch", "12"),
                },
            ),
        ];
        for (name, args, want) in cases {
            let mut sent = Vec::new();
            let answer = call(Level::Read, name, args, &mut sent);
            assert_eq!(answer["result"]["isError"], false, "{name}");
            assert_eq!(answer["result"]["content"][0]["text"], "ok", "{name}");
            assert_eq!(sent.len(), 1, "{name}");
            assert_eq!(sent[0].command, want, "{name}");
            assert_eq!(sent[0].by, Some(AgentId::new("reviewer-1")));
        }
        let mut sent = Vec::new();
        let answer = call(
            Level::Read,
            "search",
            json!({"project": "watch"}),
            &mut sent,
        );
        assert_eq!(answer["result"]["isError"], true, "no pattern");
        for invalid in [
            json!({"project":"watch"}),
            json!({"project":"watch","query":"ring","at":"main"}),
            json!({"project":"watch","query":"src/rota.rs:0"}),
            json!({"project":"watch","query":"night","callers":"yes"}),
        ] {
            let refused = call(Level::Read, "code", invalid, &mut sent);
            assert_eq!(refused["result"]["isError"], true);
        }
        let mixed = call(
            Level::Read,
            "search",
            json!({"project":"watch","pattern":"lamp","words":"lamp"}),
            &mut sent,
        );
        assert_eq!(mixed["result"]["isError"], true);
        assert!(sent.is_empty());
    }

    fn a_command_above_the_level_is_refused_and_not_sent() {
        let mut sent = Vec::new();
        let answer = call(Level::Read, "ready", json!({"issue": "ankh#1"}), &mut sent);
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty());
    }

    fn a_review_becomes_the_same_request_the_command_line_sends() {
        let mut sent = Vec::new();
        let answer = call(
            Level::Act,
            "review",
            json!({"issue": "ankh#1", "verdict": "block", "points": ["no test for a stopped clock"], "failed_checks": [2], "open_points": [1, 3]}),
            &mut sent,
        );
        assert_eq!(answer["result"]["isError"], false);
        assert_eq!(
            sent,
            [Request {
                client_id: None,
                by: Some(AgentId::new("reviewer-1")),
                secret: Some("reviewer-secret".into()),
                person: None,
                relayed: false,
                read_only: false,
                command: Command::Review {
                    issue: IssueId::new("ankh", "1"),
                    verdict: Verdict::Block {
                        points: vec!["no test for a stopped clock".into()]
                    },
                    failed: vec![2],
                    open: vec![1, 3],
                }
            }]
        );
        let mut sent = Vec::new();
        let answer = call(
            Level::Act,
            "review",
            json!({"issue": "ankh#1", "verdict": "block", "points": ["x"], "failed_checks": ["two"]}),
            &mut sent,
        );
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty());
    }

    fn ready_takes_the_pull_request_of_each_repository() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "ready",
            json!({"issue": "guild#GLD-1", "pulls": {"ui": "12", "api": 34}, "replies": ["recast the bell"]}),
            &mut sent,
        );
        assert_eq!(
            sent.first().map(|r| &r.command),
            Some(&Command::Ready {
                issue: IssueId::new("guild", "GLD-1"),
                pull: None,
                pulls: [
                    (ProjectId::new("ui"), "12".to_string()),
                    (ProjectId::new("api"), "34".to_string())
                ]
                .into(),
                replies: vec!["recast the bell".into()],
            })
        );
    }

    fn overturn_and_proposal_become_the_same_requests_the_command_line_sends() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "overturn",
            json!({"decision": 7, "option": 1, "reason": "too slow"}),
            &mut sent,
        );
        call(
            Level::Act,
            "proposal",
            json!({"rule": 2, "action": "drop"}),
            &mut sent,
        );
        call(
            Level::Act,
            "proposal",
            json!({"rule": 3, "action": "trial"}),
            &mut sent,
        );
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(
            commands,
            [
                Command::Overturn {
                    decision: DecisionId(7),
                    option: 1,
                    reason: "too slow".into()
                },
                Command::Proposal {
                    rule: RuleId(2),
                    keep: false
                },
                Command::Trial { rule: RuleId(3) }
            ]
        );
        assert!(names(Level::Act).contains(&"overturn".to_string()));
        assert!(!names(Level::Read).contains(&"proposal".to_string()));
    }

    fn move_is_offered_at_act_only_and_becomes_the_command_lines() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "move",
            json!({"issue": "radar#1", "stage": "flow:ready", "expect": 4}),
            &mut sent,
        );
        assert_eq!(
            sent.iter()
                .filter(|r| !matches!(r.command, Command::Version { .. }))
                .map(|r| r.command.clone())
                .collect::<Vec<_>>(),
            [Command::Move {
                guard: temet_work_core::version::Guard {
                    expect: Some(temet_work_core::version::Version::Revision(4)),
                    force: false
                },
                issue: IssueId::new("radar", "1"),
                stage: "flow:ready".into()
            }]
        );
        assert!(names(Level::Act).contains(&"move".to_string()));
        assert!(!names(Level::Read).contains(&"move".to_string()));
    }

    fn refine_is_offered_at_act_only_and_becomes_the_command_lines() {
        assert!(names(Level::Act).contains(&"refine".to_string()));
        assert!(!names(Level::Read).contains(&"refine".to_string()));
        let mut sent = Vec::new();
        let args = json!({
            "issue": "ankh#1",
            "title": "The gate shuts at dusk",
            "checks": [
                {"done_when": "the gate shuts at dusk", "proven_by": "the dusk test"},
                {"done_when": "Sam Vimes signs the log"}
            ],
            "send": true
        });
        let answer = call(Level::Read, "refine", args.clone(), &mut sent);
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty());
        call(Level::Act, "refine", args, &mut sent);
        call(
            Level::Act,
            "refine",
            json!({"issue": "ankh#1", "checks": []}),
            &mut sent,
        );
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(
            commands,
            [
                Command::Refine {
                    issue: IssueId::new("ankh", "1"),
                    title: Some("The gate shuts at dusk".into()),
                    checks: Some(vec![
                        temet_work_core::model::Check::new(
                            "the gate shuts at dusk",
                            "the dusk test"
                        ),
                        temet_work_core::model::Check::new("Sam Vimes signs the log", ""),
                    ]),
                    send: true,
                },
                Command::Refine {
                    issue: IssueId::new("ankh", "1"),
                    title: None,
                    checks: Some(vec![]),
                    send: false,
                },
            ]
        );
        let mut sent = Vec::new();
        let answer = call(
            Level::Act,
            "refine",
            json!({"issue": "ankh#1", "checks": [{"proven_by": "a test"}]}),
            &mut sent,
        );
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty(), "a check with no done_when is not sent");
    }

    fn hold_and_resume_are_offered_at_act_only_and_become_the_command_lines() {
        let mut sent = Vec::new();
        call(Level::Act, "hold", json!({}), &mut sent);
        call(Level::Act, "resume", json!({}), &mut sent);
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(commands, [Command::Hold, Command::Resume]);
        call(
            Level::Act,
            "read_tracker",
            json!({"project":"watch"}),
            &mut sent,
        );
        assert_eq!(
            sent[2].command,
            Command::ReadTracker {
                project: ProjectId::new("watch")
            }
        );
        let watch = || ProjectId::new("watch");
        for (name, command) in [
            ("pause_project", Command::PauseProject { project: watch() }),
            ("start_project", Command::StartProject { project: watch() }),
        ] {
            call(Level::Act, name, json!({"project":"watch"}), &mut sent);
            assert_eq!(sent.last().map(|r| &r.command), Some(&command));
        }
        for name in [
            "hold",
            "resume",
            "read_tracker",
            "pause_project",
            "start_project",
        ] {
            assert!(names(Level::Act).contains(&name.to_string()));
            assert!(!names(Level::Read).contains(&name.to_string()));
        }
    }

    fn the_machine_tools_are_offered_at_act_only_and_become_the_command_lines() {
        use temet_work_core::machine::MachineChange;
        let mut sent = Vec::new();
        call(
            Level::Act,
            "group",
            json!({"verb": "set", "id": "group-1", "projects": ["watch"], "milestones": []}),
            &mut sent,
        );
        call(
            Level::Act,
            "agent",
            json!({"verb": "set", "id": "deep", "effort": ""}),
            &mut sent,
        );
        call(
            Level::Act,
            "project",
            json!({"verb": "remove", "id": "clacks"}),
            &mut sent,
        );
        call(
            Level::Act,
            "project",
            json!({"verb": "add", "id": "github:ankh-morpork/watch", "authors": "2"}),
            &mut sent,
        );
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(commands.len(), 4);
        assert_eq!(
            commands[..3],
            [
                Command::Machine {
                    change: MachineChange::GroupSet {
                        id: "group-1".into(),
                        name: None,
                        projects: Some(vec!["watch".into()]),
                        milestones: Some(Vec::new()),
                        does: None,
                        agent: None,
                    }
                },
                Command::Machine {
                    change: MachineChange::AgentSet {
                        id: "deep".into(),
                        runtime: None,
                        model: None,
                        effort: Some(String::new()),
                    }
                },
                Command::Machine {
                    change: MachineChange::ProjectRemove {
                        id: "clacks".into()
                    }
                },
            ]
        );
        assert!(matches!(&commands[3], Command::AddProject { answers, .. }
            if answers.source == "github:ankh-morpork/watch" && answers.authors.as_deref() == Some("2")));
        let bad = call(
            Level::Act,
            "group",
            json!({"verb": "set", "id": "group-1"}),
            &mut sent,
        );
        assert_eq!(bad["result"]["isError"], true);
        assert_eq!(sent.len(), 4, "a change that changes nothing is not sent");
        for name in ["project", "group", "agent"] {
            assert!(names(Level::Act).contains(&name.to_string()));
            assert!(!names(Level::Read).contains(&name.to_string()));
        }
    }

    fn the_milestone_tools_are_offered_at_act_only_and_become_the_command_lines() {
        use temet_work_core::ids::MilestoneId;
        use temet_work_core::milestone_run::Action;
        let (project, milestone) = (ProjectId::new("watch"), MilestoneId::new("Hogswatch"));
        let both = json!({"project": "watch", "milestone": "Hogswatch"});
        let with = |key: &str, value: &str| {
            let mut args = both.clone();
            args[key] = json!(value);
            args
        };
        for timed in [false, true] {
            let mut input = with("until", "verify-Watch");
            if timed {
                input["at"] = json!("18:00");
            }
            assert!(
                matches!(command("milestone_run", &input).unwrap(), Command::RunMilestone { until: Some(name), at_ms, .. }
                if name == "verify-Watch" && at_ms.is_some() == timed)
            );
        }
        let calls = [
            ("milestone_run", with("until", "check")),
            ("milestone_pause", both.clone()),
            ("milestone_resume", both.clone()),
            ("milestone_stop", both.clone()),
            ("milestone_cancel", with("action", "pause")),
        ];
        let mut sent = Vec::new();
        for (name, args) in &calls {
            call(Level::Act, name, args.clone(), &mut sent);
            assert!(names(Level::Act).contains(&name.to_string()));
            assert!(!names(Level::Read).contains(&name.to_string()));
        }
        let commands: Vec<_> = sent
            .iter()
            .filter(|r| !matches!(r.command, Command::Version { .. }))
            .map(|r| r.command.clone())
            .collect();
        let (p, m) = (project, milestone);
        assert_eq!(
            commands,
            [
                Command::RunMilestone {
                    guard: temet_work_core::version::Guard {
                        expect: Some(temet_work_core::version::Version::Revision(4)),
                        force: false
                    },
                    project: p.clone(),
                    milestone: m.clone(),
                    until: Some("check".into()),
                    at_ms: None
                },
                Command::PauseMilestone {
                    guard: temet_work_core::version::Guard {
                        expect: Some(temet_work_core::version::Version::Revision(4)),
                        force: false
                    },
                    project: p.clone(),
                    milestone: m.clone(),
                    at_ms: None
                },
                Command::ResumeMilestone {
                    guard: temet_work_core::version::Guard {
                        expect: Some(temet_work_core::version::Version::Revision(4)),
                        force: false
                    },
                    project: p.clone(),
                    milestone: m.clone(),
                    at_ms: None
                },
                Command::StopMilestone {
                    guard: temet_work_core::version::Guard {
                        expect: Some(temet_work_core::version::Version::Revision(4)),
                        force: false
                    },
                    project: p.clone(),
                    milestone: m.clone(),
                    at_ms: None
                },
                Command::CancelMilestoneAt {
                    guard: temet_work_core::version::Guard {
                        expect: Some(temet_work_core::version::Version::Revision(4)),
                        force: false
                    },
                    project: p,
                    milestone: m,
                    action: Action::Pause
                },
            ]
        );
        let mut none = Vec::new();
        let bad = call(Level::Act, "milestone_pause", with("at", "soon"), &mut none);
        assert_eq!(bad["result"]["isError"], true);
        assert!(none.is_empty(), "a time that is none is not sent");
    }

    fn step_session_commands() {
        for name in ["called", "points"] {
            let c = command(name, &json!({"step":"watch#12:4"})).unwrap();
            assert_eq!(c.name(), name);
            assert!(c.person_only() && !c.changes());
            assert!(command(name, &json!({"step":"watch#12:0"})).is_err());
        }
        let warm = command(
            "warm",
            &json!({"project": "watch", "stage": "plan", "expect": 3}),
        );
        assert!(
            matches!(&warm, Ok(Command::Warm { stage, guard, .. }) if stage == "plan"
                && guard.expect == Some(temet_work_core::version::Version::Revision(3))),
            "{warm:?}"
        );
        let off = command("warm", &json!({"project": "watch", "off": true})).unwrap();
        assert!(
            matches!(&off, Command::Set { key, value, .. } if key == "warm" && value == "false")
        );
        assert!(off.version_target().is_some());
        for wrong in [json!({"project": "watch"}), json!({"stage": "plan"})] {
            assert!(command("warm", &wrong).is_err(), "{wrong}");
        }
        assert!(names(Level::Act).contains(&"warm".to_string()));
        assert!(!names(Level::Read).contains(&"warm".to_string()));
        assert!(
            matches!(command("resume_agent",&json!({"agent":"carrot","at":"4-abc"})),Ok(Command::ResumeAgent{at:Some(at),..}) if at=="4-abc")
        );
    }

    fn stop_and_start_are_offered_at_act_only_and_become_the_command_lines() {
        assert!(command("resume_agent", &json!({})).is_err());
        let mut resumed = Vec::new();
        call(
            Level::Act,
            "resume_agent",
            json!({"agent": "carrot"}),
            &mut resumed,
        );
        assert_eq!(
            resumed[0].command,
            Command::ResumeAgent {
                at: None,
                agent: AgentId::new("carrot")
            }
        );
        resumed.clear();
        call(
            Level::Read,
            "resume_agent",
            json!({"agent": "carrot"}),
            &mut resumed,
        );
        assert!(resumed.is_empty());
        assert!(names(Level::Act).contains(&"resume_agent".to_string()));
        assert!(!names(Level::Read).contains(&"resume_agent".to_string()));

        let mut sent = Vec::new();
        call(Level::Act, "stop", json!({"agent": "author-3"}), &mut sent);
        call(Level::Act, "start", json!({"issue": "ankh#1"}), &mut sent);
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(
            commands,
            [
                Command::Stop {
                    agent: AgentId::new("author-3")
                },
                Command::Start {
                    issue: IssueId::new("ankh", "1")
                }
            ]
        );
        for name in ["stop", "start"] {
            assert!(names(Level::Act).contains(&name.to_string()));
            assert!(!names(Level::Read).contains(&name.to_string()));
        }
        let mut refused = Vec::new();
        call(
            Level::Read,
            "stop",
            json!({"agent": "author-3"}),
            &mut refused,
        );
        assert!(refused.is_empty(), "nothing is sent at read");
    }

    fn assign_and_unassign_are_offered_at_act_only_and_become_the_command_lines() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "assign",
            json!({"issue": "watch#12", "agent": "reviewer-4"}),
            &mut sent,
        );
        call(
            Level::Act,
            "unassign",
            json!({"issue": "watch#12", "agent": "author-2"}),
            &mut sent,
        );
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(
            commands,
            [
                Command::Assign {
                    issue: IssueId::new("watch", "12"),
                    agent: AgentId::new("reviewer-4"),
                },
                Command::Unassign {
                    issue: IssueId::new("watch", "12"),
                    agent: AgentId::new("author-2"),
                }
            ]
        );
        for name in ["assign", "unassign"] {
            assert!(names(Level::Act).contains(&name.to_string()));
            assert!(!names(Level::Read).contains(&name.to_string()));
        }
        let mut sent = Vec::new();
        let answer = call(
            Level::Act,
            "assign",
            json!({"issue": "watch#12"}),
            &mut sent,
        );
        assert_eq!(answer["result"]["isError"], true, "no agent");
        assert!(sent.is_empty());
    }

    fn choose_is_offered_at_act_becomes_the_command_lines_choice_and_is_refused_at_read() {
        assert!(names(Level::Act).contains(&"choose".to_string()));
        assert!(!names(Level::Read).contains(&"choose".to_string()));
        let args = json!({
            "issue": "ankh#1",
            "question": "Which way does the clacks message go?",
            "options": ["clacks", "pigeon", "Post Office"],
            "took": "pigeon",
            "why": "the towers are down",
            "cost": "medium"
        });
        let mut sent = Vec::new();
        let answer = call(Level::Read, "choose", args.clone(), &mut sent);
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty());
        let answer = call(Level::Act, "choose", args.clone(), &mut sent);
        assert_eq!(answer["result"]["isError"], false);
        let mut no_cost = args;
        no_cost.as_object_mut().map(|a| a.remove("cost"));
        call(Level::Act, "choose", no_cost, &mut sent);
        let commands: Vec<_> = sent.iter().map(|r| r.command.clone()).collect();
        assert_eq!(
            commands,
            [
                crate::cli::tests::pigeon(Some("medium")),
                crate::cli::tests::pigeon(None)
            ]
        );
        assert_eq!(sent[0].by, Some(AgentId::new("reviewer-1")));
    }

    fn file_and_investigated_become_the_same_requests_the_command_line_sends() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "file",
            json!({"project": "ankh", "title": "Wind the clock", "body": "Wind it", "milestone": "First", "depends_on": ["ankh#12"], "part_of": "ankh#8"}),
            &mut sent,
        );
        call(
            Level::Act,
            "investigated",
            json!({"group": "watch"}),
            &mut sent,
        );
        let commands: Vec<Command> = sent.into_iter().map(|r| r.command).collect();
        assert_eq!(
            commands,
            [
                Command::File {
                    labels: Vec::new(),
                    part_of: Some(IssueId::new("ankh", "8")),
                    project: ProjectId::new("ankh"),
                    title: "Wind the clock".into(),
                    body: "Wind it".into(),
                    milestone: Some("First".into()),
                    depends_on: vec![IssueId::new("ankh", "12")],
                },
                Command::Investigated {
                    group: temet_work_core::ids::GroupId::new("watch"),
                },
            ]
        );
    }

    fn depend_acts_and_becomes_the_same_request_the_command_line_sends() {
        assert!(names(Level::Act).contains(&"depend".to_string()));
        assert!(!names(Level::Read).contains(&"depend".to_string()));
        let mut sent = Vec::new();
        call(
            Level::Act,
            "depend",
            json!({"issue": "ankh#2", "on": ["ankh#1", "klatch#4"]}),
            &mut sent,
        );
        let line = crate::cli::request(
            &["depend", "ankh#2", "ankh#1", "klatch#4"].map(String::from),
            None,
            |_| Err("no files".into()),
        )
        .expect("request");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].command, line.command);
        let refused = call(
            Level::Act,
            "depend",
            json!({"issue": "ankh#2", "on": ["one"]}),
            &mut sent,
        );
        assert!(refused.to_string().contains("is not an issue"), "{refused}");
    }

    fn closed_becomes_the_same_request_the_command_line_sends() {
        let mut sent = Vec::new();
        call(Level::Read, "closed", json!({"group": "watch"}), &mut sent);
        let commands: Vec<Command> = sent.into_iter().map(|r| r.command).collect();
        assert_eq!(
            commands,
            [Command::Closed {
                group: temet_work_core::ids::GroupId::new("watch"),
            }]
        );
    }

    fn a_plan_is_structured_not_yaml() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "plan",
            json!({"issue": "ankh#1", "labels":["lamps"],"functions":["light_lamp"],"depends_on":[7,"klatch#3"],"checks": [{"done_when": "the clock strikes", "proven_by": "listening"}]}),
            &mut sent,
        );
        assert!(
            matches!(&sent[0].command, Command::Plan { plan, .. } if plan.checks.len() == 1 && plan.labels == ["lamps"] && plan.functions == ["light_lamp"] && plan.depends_on == [IssueId::new("","7"),IssueId::new("klatch","3")] && plan.change.is_none() && plan.finding.is_none())
        );
        let mut args = json!({"issue": "ankh#1", "change": "none", "finding": "The clock is right.", "checks": [{"done_when": "the clock strikes", "proven_by": "listening"}]});
        call(Level::Act, "plan", args.clone(), &mut sent);
        assert!(
            matches!(&sent[1].command, Command::Plan { plan, .. } if plan.finding() == Some("The clock is right."))
        );
        args["change"] = "some".into();
        call(Level::Act, "plan", args, &mut sent);
        assert_eq!(sent.len(), 2, "an unknown change is refused");
    }

    fn peer_question_commands() {
        for (name, args, line) in [
            (
                "ask",
                json!({"issue":"watch#12","role":"refiner","text":"Which gate?"}),
                "ask watch#12 refiner -",
            ),
            (
                "answer",
                json!({"issue":"watch#12","question":4,"text":"West"}),
                "answer watch#12 4 -",
            ),
            (
                "questions",
                json!({"issue":"watch#12","before":7}),
                "questions watch#12 --before 7",
            ),
        ] {
            let mut sent = Vec::new();
            let write = name != "questions";
            if write {
                assert_eq!(
                    call(Level::Read, name, args.clone(), &mut sent)["result"]["isError"],
                    true
                );
                assert!(sent.is_empty());
            }
            let level = if write { Level::Act } else { Level::Read };
            call(level, name, args.clone(), &mut sent);
            let words = line
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            let cmd =
                crate::cli::request(&words, None, |_| Ok(args["text"].as_str().unwrap().into()))
                    .unwrap()
                    .command;
            assert_eq!(sent.len(), 1, "{name}");
            assert_eq!(sent[0].command, cmd);
            assert_eq!(sent[0].command.changes(), write);
            assert_eq!(sent[0].secret.as_deref(), Some("reviewer-secret"));
        }
        let mut sent = Vec::new();
        for n in [json!(0), json!(-1), json!(4294967296_u64), json!("3")] {
            call(
                Level::Read,
                "questions",
                json!({"issue":"watch#12","before":n}),
                &mut sent,
            );
        }
        assert!(sent.is_empty());
    }

    fn tell_is_an_act_tool_and_preserves_the_sender_and_message() {
        assert!(names(Level::Act).contains(&"tell".into()));
        assert!(!names(Level::Read).contains(&"tell".into()));
        let args =
            json!({"issue": "watch#12", "role": "author", "text": "Does the rota cover the Yard?"});
        let mut sent = Vec::new();
        let answer = call(Level::Read, "tell", args.clone(), &mut sent);
        assert_eq!(answer["result"]["isError"], true);
        assert!(sent.is_empty());
        call(Level::Act, "tell", args, &mut sent);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].by, Some(AgentId::new("reviewer-1")));
        assert_eq!(
            sent[0].command,
            Command::Tell {
                issue: IssueId::new("watch", "12"),
                role: "author".into(),
                text: "Does the rota cover the Yard?".into(),
            }
        );
    }

    fn set_and_unset_are_offered_only_at_the_act_level() {
        let read = names(Level::Read);
        assert!(read.contains(&"settings".to_string()));
        assert!(!read.contains(&"set".to_string()) && !read.contains(&"unset".to_string()));
        let act = names(Level::Act);
        assert!(act.contains(&"set".to_string()) && act.contains(&"unset".to_string()));
        let mut sent = Vec::new();
        for name in ["set", "unset"] {
            let args = json!({"target": "radar#44", "key": "model", "value": "opus"});
            let answer = call(Level::Read, name, args, &mut sent);
            assert_eq!(answer["result"]["isError"], true, "{name}");
        }
        assert!(sent.is_empty(), "nothing above the level was sent");
    }

    fn settings_set_and_unset_become_the_commands_the_command_line_sends() {
        let mut sent = Vec::new();
        call(
            Level::Read,
            "settings",
            json!({"target": "radar#44", "role": "author"}),
            &mut sent,
        );
        call(
            Level::Act,
            "set",
            json!({"target": "radar:Slack sign-in rework", "role": "reviewer", "key": "runtime", "value": "codex"}),
            &mut sent,
        );
        call(
            Level::Act,
            "unset",
            json!({"target": "global", "key": "model"}),
            &mut sent,
        );
        use temet_work_core::version::{Guard, Version};
        assert_eq!(
            sent.len(),
            5,
            "settings plus one read and one write per change"
        );
        assert_eq!(
            sent[0].command,
            Command::Settings {
                json: false,
                target: Target::Issue(IssueId::new("radar", "44")),
                role: Some(Role::Author),
            }
        );
        let (pairs, tail) = sent[1..].as_chunks::<2>();
        assert!(tail.is_empty());
        for [read, write] in pairs {
            assert!(
                matches!(&read.command, Command::Version { target } if Some(target) == write.command.version_target().as_ref())
            );
            assert_eq!(read.client_id, None);
            assert!(write.client_id.is_some());
            assert_eq!(read.by, write.by);
            assert_eq!(read.secret, write.secret);
            assert_eq!(write.by, Some(AgentId::new("reviewer-1")));
            assert_eq!(write.secret.as_deref(), Some("reviewer-secret"));
            assert_eq!(
                write.command.guard(),
                Some(Guard {
                    expect: Some(Version::Revision(4)),
                    force: false
                })
            );
        }
        assert!(
            matches!(&sent[2].command, Command::Set { key, value, .. } if key == "runtime" && value == "codex")
        );
        assert!(matches!(&sent[4].command, Command::Unset { key, .. } if key == "model"));

        let run = |expect: Option<&str>, replies: Vec<Reply>| {
            let mut args = json!({
                "target": "watch#12", "key": "model", "value": "codex",
                "role": "reviewer", "client_id": "carrot-12"
            });
            if let Some(expect) = expect {
                args["expect"] = json!(expect);
            }
            let msg = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                "params": {"name": "set", "arguments": args}});
            let mut replies = replies.into_iter();
            let mut sent = Vec::new();
            let answer = handle(
                &msg,
                Level::Act,
                Some("reviewer-1"),
                Some("reviewer-secret"),
                None,
                &mut |request| {
                    sent.push(serde_json::to_value(request).unwrap());
                    Ok(replies.next().expect("an unexpected transport call"))
                },
            )
            .expect("a tool answer");
            assert!(replies.next().is_none(), "all expected calls were made");
            for request in &sent {
                assert_eq!(request["by"], "reviewer-1");
                assert_eq!(request["secret"], "reviewer-secret");
            }
            (sent, answer["result"].clone())
        };

        let (sent, result) = run(
            Some("setting-v4"),
            vec![Reply::Done {
                text: "kept".into(),
            }],
        );
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["client_id"], "carrot-12");
        assert_eq!(sent[0]["command"]["command"], "set");
        assert_eq!(sent[0]["command"]["expect"], "setting-v4");
        assert_eq!(result["isError"], false);

        let (sent, result) = run(
            None,
            vec![Reply::Refused {
                why: "the version is unavailable".into(),
                conflict: None,
            }],
        );
        assert_eq!(sent.len(), 1);
        assert!(sent[0]["client_id"].is_null());
        assert_eq!(sent[0]["command"]["command"], "version");
        assert_eq!(result["isError"], true);
        assert_eq!(
            result["content"][0]["text"],
            "refused: the version is unavailable"
        );

        let (sent, result) = run(
            None,
            vec![
                Reply::Version {
                    version: Version::Token("setting-v4".into()),
                },
                Reply::version_refused(temet_work_core::version::Refusal {
                    why: "the record changed since it was read".into(),
                    current: Some(Version::Token("setting-v5".into())),
                }),
            ],
        );
        assert_eq!(sent.len(), 2);
        assert!(sent[0]["client_id"].is_null());
        assert_eq!(sent[0]["command"]["command"], "version");
        assert_eq!(sent[1]["client_id"], "carrot-12");
        assert_eq!(sent[1]["command"]["command"], "set");
        assert_eq!(sent[1]["command"]["expect"], "setting-v4");
        assert_eq!(result["isError"], true);
        assert_eq!(
            result["content"][0]["text"],
            "refused: changed (current version setting-v5): the record changed since it was read"
        );
    }

    fn a_plan_may_carry_task_level_settings() {
        let mut sent = Vec::new();
        call(
            Level::Act,
            "plan",
            json!({"issue": "ankh#1", "checks": [{"done_when": "a", "proven_by": "b"}],
                   "settings": {"model": "opus", "starts": 5, "ci": false}}),
            &mut sent,
        );
        let Command::Plan { plan, .. } = &sent[0].command else {
            panic!("not a plan");
        };
        assert_eq!(plan.settings["model"], Setting::Text("opus".into()));
        assert_eq!(plan.settings["starts"], Setting::Number(5));
        assert_eq!(plan.settings["ci"], Setting::Flag(false));
    }

    fn the_plan_tool_says_a_model_is_the_authors() {
        let plan = tools()
            .into_iter()
            .find(|t| t.name == "plan")
            .expect("offered");
        let said = plan.schema["properties"]["settings"]["description"]
            .as_str()
            .expect("described");
        assert!(
            said.contains("A model you set is the author's only"),
            "{said}"
        );
        assert!(
            said.contains("reviewers, arbiters and refiners are a person's to set"),
            "{said}"
        );
    }

    fn initialize_answers_and_a_notification_gets_nothing() {
        let mut send = |_: &Request| Err("not called".to_string());
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}});
        let answer = handle(&init, Level::Read, None, None, None, &mut send).expect("an answer");
        assert_eq!(answer["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(answer["result"]["serverInfo"]["name"], "temet-work");
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert!(handle(&note, Level::Read, None, None, None, &mut send).is_none());
    }
}
