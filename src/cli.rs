//! The command line's arguments, read into a request for the daemon.

use std::path::Path;

use temet_work_core::command::body_filed_by;
use temet_work_core::ids::{AgentId, DecisionId, GroupId, IssueId, ProjectId, RuleId};
use temet_work_core::model::{Plan, Role};
use temet_work_core::settings::Target;
use temet_work_core::view::StageWord;
use temet_work_core::{At, Command, Request, Verdict};

pub use temet_work_core::launch::{AGENT_VAR, SECRET_VAR};

/// How to call `temet-work`.
pub const USAGE: &str = "\
temet-work                                  a person at a desktop: opens the app's window
temet-work status [--json]                  the state as text, or with --json as data
temet-work issue ISSUE                      one issue in full, with its text from the last sync
temet-work note ISSUE --kind KIND -         records a note on an open issue, its text on standard input:
                                            KIND is result, finding, tried or handoff
temet-work notes ISSUE [--kind K] [--stage S]  the notes on an issue, done or open
temet-work tell ISSUE ROLE -                an agent's: sends a message to the agent of ROLE (refiner,
                                            author, reviewer or arbiter) on the issue it works on, its
                                            text on standard input; it arrives once that agent's turn
                                            ends, and an ended one is resumed to read it
temet-work notes --search WORDS [--project P] [--kind K]  the notes on any issue holding WORDS
temet-work thread ISSUE [--after N]         the issue's recorded activity (also: timeline)
temet-work scores [--by brief|agent|stage|workflow|project|lessons|corpus] [--since YYYY-MM-DD]
                                            issues and steps scored from what happened to them
temet-work decisions ISSUE                  the decisions made on an issue, done or open
temet-work cases build PROJECT              a person's: turns PROJECT's merged issues into eval cases
temet-work cases PROJECT [--holdout] [--case KEY]  a person's: the eval cases, kept or refused with why;
                                            the analyst reads the working set's alone
temet-work replay --cases PROJECT[:holdout] --stage STAGE --variant FILE --budget DOLLARS [--json]
                                            a person's: runs STAGE (plan, plan-review, review or implement)
                                            of each case with the variant and with the current setup, on a
                                            daemon of its own, and reports the difference; other flags:
                                            --control FILE, --runs N, --set V, --limit MINUTES, --check CMD,
                                            --check-limit MINUTES, --database REF, --checkout PATH,
                                            --runner herdr|tmux, --asked-by person|gate:ID
temet-work closed GROUP                     every issue a person closed where GROUP takes issues from
temet-work screen AGENT                     what an agent's terminal shows now
temet-work change ISSUE [PROJECT] [--by-commit]
                                            each open pull request of the issue whole, from
                                            where its branch left the default branch; with
                                            --by-commit each commit with its id, message and diff
temet-work show PROJECT PATH [--at ISSUE|COMMIT]
                                            a file of the repository, or a folder's entries, at
                                            the default branch's head, the issue's pull request
                                            head or a commit
temet-work search PROJECT PATTERN [--at ISSUE|COMMIT]
                                            each line matching PATTERN (a regular expression,
                                            as grep -E) as path:line:text, at the same points
temet-work ci ISSUE                         each check of the issue's pull requests, and the
                                            output of each failing one
temet-work plan ISSUE FILE                  a refiner's plan, as YAML; FILE - reads it from standard input
temet-work ready ISSUE PULL|REPO=PULL...     the pull request is open and the checks hold;
                                            PULL is its number, needed the first time;
                                            the first ready after a block takes
                                            --reply TEXT once for each of its points
temet-work review ISSUE approve
temet-work review ISSUE block POINT...      what to fix, one argument each; --failed N
                                            for each check that does not hold, and
                                            --open N for each point of the round before
                                            still not dealt with, each counted from 1; on
                                            an issue that changes several repositories,
                                            a point may start with REPO: to name its own
temet-work rule ISSUE approve REASON
temet-work rule ISSUE fix REASON
temet-work choose ISSUE --question TEXT --option TEXT --option TEXT [--option TEXT...]
           --took TEXT --why TEXT --cost low|medium|high
                                            an agent's: record a choice on the issue it works on, as
                                            a decision a person can overturn; --took is one of the
                                            options as written, --cost what overturning it costs;
                                            work carries on at once
temet-work overturn DECISION OPTION REASON
                                            a person's: choose another option of a decision, as
                                            `status` numbers them; REASON is required
temet-work proposal RULE keep|drop|trial    a person's: keep or drop a rule proposed from an overturn,
                                            or try it on the next trial_issues issues its group
                                            starts, after which it is kept or reverted
temet-work experiment start PROJECT --share N --score KEY --better lower|higher --issues N
          [--spend CENTS] [--cost-percent P] [--gate ID [--replay FILE]] [--role ROLE]
          (--brief FILE | --corpus NAME | --stages FILE | [--runtime R] [--model M] [--effort E])
                                            a person's: try a variant on N percent of PROJECT's new
                                            issues, kept or reverted by the score KEY once each arm
                                            has --issues done; the outcome is a decision a person
                                            can overturn. --spend ends it reverted when its issues
                                            cost that much; --cost-percent caps the variant's cost
                                            per issue as a percent of the control's
temet-work experiments                      the running and finished experiments, rule trials among
                                            them as rule-N, with their arms and results
temet-work refine ISSUE [--title TEXT] [--check TEXT [--proven-by TEXT]]... [--no-checks] [--send]
                                            a person's: write the issue's title to its tracker and
                                            set the checks a person holds it to, each --check
                                            followed by what proves it if you name it; --check
                                            replaces them, --no-checks removes them all, and with
                                            neither they stay; --send hands it to a refiner now
temet-work hold                             a person's: hold the daemon, so no issue is taken, no
                                            investigation starts, and an issue with nothing merged
                                            gets no new agent, fix, review or merge; agents at
                                            work finish their turn
temet-work resume                           a person's: lift the hold, so work starts again
temet-work move ISSUE STAGE                 a person's: move an issue back to new, to be refined
                                            again, or to ready, for a new author; STAGE is one of
                                            new, refining, ready, working, in_review, fixing,
                                            arbitration, merging, done, and any other move is
                                            refused with its reason
temet-work stop AGENT                       a person's: stop one agent's terminal; no agent starts
                                            on its issue until temet-work start ISSUE
temet-work start ISSUE                      a person's: let agents start again on an issue whose
                                            agent a person stopped; that agent stays stopped
temet-work assign ISSUE AGENT               a person's: move a running refiner, reviewer or arbiter
                                            onto an issue whose stage needs that role now; the
                                            issue's agent of that role is stopped, and the issue
                                            the moved one left gets a fresh one
temet-work unassign ISSUE AGENT             a person's: take an agent off the issue it works on and
                                            stop its session now; the issue gets a fresh agent of
                                            that role once it has ended, if its stage needs one
temet-work file PROJECT TITLE BODY [--milestone M] [--depends-on ISSUE]...
                                            an investigator's: file an issue in a project or area its
                                            group takes; BODY - reads it from standard input; each
                                            --depends-on links it in the tracker as blocked by that
                                            issue, or, for a tracker that does not link, names it
                                            on a Depends on line of BODY; the reply names the new
                                            issue
temet-work depend ISSUE ON [ON...]          a person's, the issue's refiner's or author's, or the
                                            investigator's that filed it: link the issue in its
                                            tracker as blocked by each ON; its author does not start
                                            until they are done, and one already started carries on
temet-work investigated GROUP               an investigator's: its group's investigation is done
temet-work offer FILE                       an analyst's: offer one change, as JSON with project, role,
                                            pattern, change, expects_fix and expects_break (the
                                            working-set cases it expects to fix and to break);
                                            FILE - reads it from standard input
temet-work analysed GROUP                   an analyst's: its group's analysis is done
temet-work offerings                        the changes the analyst offered, with what came of each
temet-work offering overturn ID GATE REASON
                                            a person's: overturn an offering's step at GATE (offer,
                                            working or holdout); at offer, a withdrawal
temet-work corpus [GATE]                    the pieces of instruction text sessions run under, with
                                            the gate on each change to them; with GATE (N or
                                            gate-N), that gate whole
temet-work corpus near GATE                 the passages of GATE's changed text that are close to a
                                            passage elsewhere in the corpus it is checked against
temet-work corpus report GATE FILE          the gate's corpus reviewer's: its report, a line each of
                                            contradiction PATH:LINE PATH:LINE WHY, repeat PATH:LINE
                                            PATH:LINE WHY, or none; FILE - reads it from standard
                                            input, and the near passages go with it
temet-work corpus resolve GATE N REASON     a person's: set the gate's conflict N (counted from 1, as
                                            the gate's page numbers them) aside
temet-work corpus propose --why TEXT (--file SCOPE PATH FILE | --remove SCOPE PATH
           | --stages PROJECT FILE)...
                                            an agent's: propose a change to the instructions, which
                                            the gate checks before it is put in place; SCOPE is
                                            work:PROJECT, config:MACHINE:FOLDER or rules, and
                                            --stages takes a JSON list of stages
temet-work corpus apply GATE [--machine NAME]
                                            a person's, on the folder's machine: write the text the
                                            gate put in place in its config folder files, once each
                                            still holds the gate's other text; NAME is the machine's
                                            name in the daemon's [[project.checkout]], else local
temet-work steps ISSUE                      the issue's steps, as JSON
temet-work steps --project PROJECT [--open] every step of the project's issues, with --open only
                                            those that still run
temet-work text PROJECT KEY                 the text kept under KEY in PROJECT, as JSON
temet-work set TARGET [--role ROLE] KEY VALUE
                                            give a setting a value at one level
temet-work unset TARGET [--role ROLE] KEY   remove it, so the next level answers
temet-work settings TARGET [--role ROLE]    every setting in effect there, and the level that set it
temet-work mcp [--allow read|act]           the same views and commands as MCP tools, for agents;
                                            read (the default) offers status, issue, closed,
                                            screen, settings, change, show, search and ci
temet-work parts                            the parts in this build
temet-work add FOLDER|REPOSITORY [--path P] [--id ID] [--authors N|main] [--group G]
           [--does STAGES] [--agent A] [--runtime R] [--model M] [--effort E] [--no-group] [--print]
           [--config FILE]
                                            a person's: adds a project from what its repository
                                            says, asking for the rest at a terminal; opens a pull
                                            request adding its .temet-work/config.toml when it has
                                            none, and writes its entry in the machine file;
                                            --print writes nothing and prints both files
temet-work new REPOSITORY --path P [...]     a person's: creates the repository with its
                                            .temet-work/config.toml as the first commit, then
                                            adds it as add does
temet-work check [--config FILE]            reads the machine file and each project's own file,
                                            starts no agent, and prints each project, agent and
                                            group as it would run; exits 1 naming each value not
                                            true of this machine. Its [[extension]] programs are
                                            started and asked what they are, as at a start
temet-work health [--wait SECONDS]          whether the daemon answers, waiting up to SECONDS,
                                            its readings against their budgets, its open health
                                            problems, and how often this machine's daemon started
                                            in the last 10 minutes; exits 1 when it does not
                                            answer, anything is over budget, or it started 5
                                            times since the last install
temet-work daemon-failed [--config FILE]    tells each project's notify webhook that systemd
                                            stopped the daemon; run by temet-workd-failed.service
temet-work ext test PROGRAM [ARG...]        runs the contract checks of the program's family,
                                            runtime, runner or tracker, through the subprocess
                                            bridge, with no daemon; prints pass, or exits 1
                                            naming the check that failed. A tracker takes
                                            --project NAME, the project the checks read,
                                            --writable KEY, an issue they may change, and
                                            --secret REF, where its token is, before PROGRAM
temet-work token [--new]                    a person's, on the daemon's machine: make the token a
                                            client presents over TCP (listen in the machine file)
                                            and print its file's path; --new replaces one
temet-work web-token [--new]                a person's: makes the status page's token file,
                                            readable by you alone, and prints its path; --new
                                            replaces one that is there
temet-work --version                        the version and the build id

GROUP is a group's id, as status lists it.
ISSUE is project#key, such as radar#44. TARGET is global, an area or project id, a
milestone as project:Milestone name, or an issue. ROLE is refiner, author, reviewer,
arbiter, investigator or analyst. Agents' commands are recorded as theirs
through TEMET_WORK_AGENT and carry the secret in TEMET_WORK_AGENT_TOKEN; the
daemon sets both when it starts an agent.";

/// The flag that asks `status` for data.
pub const JSON: &str = "--json";

/// The flag before each of the author's replies in `ready`.
const REPLY: &str = "--reply";

/// The flag before each check a reviewer's block finds does not hold.
const FAILED: &str = "--failed";

/// The flag before each point of the round before a reviewer's block keeps open.
const OPEN: &str = "--open";

/// What `--json` on a command other than `status` is answered with.
pub fn json_refused() -> String {
    format!("{JSON} goes with status and replay only\n\n{USAGE}")
}

/// Whether `args` give [`JSON`] as a flag. In a command's free text (a value, a
/// title or body, a review point or a reason) it is a word like any other.
fn has_json(args: &[String]) -> bool {
    let word = |i: usize| args.get(i).map(String::as_str);
    let before_text = match word(0) {
        Some("file" | "choose" | "show" | "search" | "refine") => 2,
        Some("set" | "rule" | "overturn") => 3,
        Some("offering") => 4,
        Some("corpus") if word(1) == Some("resolve") => 4,
        Some("corpus") => 2,
        Some("review") if word(2) == Some("block") => 3,
        Some("ready") => args.iter().position(|a| a == REPLY).unwrap_or(args.len()),
        _ => args.len(),
    };
    args.iter().take(before_text).any(|a| a == JSON)
}

/// A plan from its YAML text.
pub fn plan(yaml: &str) -> Result<Plan, String> {
    serde_saphyr::from_str(yaml).map_err(|e| format!("the plan is not readable: {e}"))
}

/// Takes `--role ROLE` out of `args`, wherever it is.
fn take_role(args: &[String]) -> Result<(Vec<String>, Option<Role>), String> {
    let (rest, role) = take(args, "--role")?;
    Ok((rest, role.as_deref().map(Role::parse).transpose()?))
}

/// `experiment start PROJECT ...`, with `--role` already taken out: the variant is one
/// of `--brief FILE`, `--corpus NAME`, `--stages FILE`, or an agent's `--runtime`,
/// `--model` and `--effort`, for `role` (the author's when none).
fn experiment_start(
    args: &[String],
    role: Option<Role>,
    read: &impl Fn(&Path) -> Result<String, String>,
) -> Result<temet_work_core::experiment::Start, String> {
    use temet_work_core::experiment::{Better, Budget, Judge, Origin, Start, Variant};
    let mut rest = args.to_vec();
    let mut flag = |name: &str| -> Result<Option<String>, String> {
        let (r, v) = take(&rest, name)?;
        rest = r;
        Ok(v)
    };
    let number = |name: &str, v: Option<String>| -> Result<Option<u64>, String> {
        v.map(|s| {
            s.parse::<u64>()
                .map_err(|_| format!("{name} takes a whole number, not {s}"))
        })
        .transpose()
    };
    let share = number("--share", flag("--share")?)?.ok_or("experiment start needs --share")?;
    let score = flag("--score")?.ok_or("experiment start needs --score")?;
    let better = Better::parse(&flag("--better")?.ok_or("experiment start needs --better")?)?;
    let size = number("--issues", flag("--issues")?)?.ok_or("experiment start needs --issues")?;
    let spend_cents = number("--spend", flag("--spend")?)?;
    let cost_percent = number("--cost-percent", flag("--cost-percent")?)?
        .map(|p| u32::try_from(p).map_err(|_| format!("--cost-percent {p} is too large")))
        .transpose()?;
    let gate = flag("--gate")?;
    let replay = flag("--replay")?;
    let brief = flag("--brief")?;
    let corpus = flag("--corpus")?;
    let stages = flag("--stages")?;
    let runtime = flag("--runtime")?;
    let model = flag("--model")?;
    let effort = flag("--effort")?;
    let role = role.unwrap_or(Role::Author);
    let agent = runtime.is_some() || model.is_some() || effort.is_some();
    let variant = match (brief, corpus, stages, agent) {
        (Some(file), None, None, false) => Variant::Brief {
            role,
            text: read(Path::new(&file))?,
        },
        (None, Some(name), None, false) => Variant::Corpus { role, name },
        (None, None, Some(file), false) => Variant::Stages {
            stages: serde_json::from_str(&read(Path::new(&file))?)
                .map_err(|e| format!("--stages takes a file holding a JSON list of stages: {e}"))?,
        },
        (None, None, None, true) => Variant::Agent {
            role,
            runtime,
            model,
            effort,
        },
        _ => {
            return Err(
                "experiment start takes one variant: --brief FILE, --corpus NAME, --stages FILE, \
                 or --runtime, --model and --effort"
                    .into(),
            );
        }
    };
    let replay = match (&gate, replay) {
        (_, None) => Vec::new(),
        (Some(_), Some(file)) => serde_json::from_str(&read(Path::new(&file))?).map_err(|e| {
            format!(
                "--replay takes a file holding a JSON list of measures, each with measure, \
                 difference, low, high and cost_cents: {e}"
            )
        })?,
        (None, Some(_)) => return Err("--replay goes with --gate: it is the gate's report".into()),
    };
    let project = rest
        .get(2)
        .ok_or_else(|| format!("missing PROJECT\n\n{USAGE}"))?;
    if let Some(extra) = rest.get(3) {
        return Err(format!(
            "experiment start takes one PROJECT, not also {extra}"
        ));
    }
    Ok(Start {
        project: ProjectId::new(project.as_str()),
        variant,
        share: u8::try_from(share).unwrap_or(u8::MAX),
        judge: Judge { score, better },
        size,
        budget: Budget {
            spend_cents,
            cost_percent,
        },
        origin: gate.map_or_else(|| Origin::Person("person".into()), Origin::Gate),
        replay,
    })
}

/// The analyst's offer from its JSON, whose role may be written as a role's
/// word (`author`) or as the core writes it (`Author`).
pub(crate) fn offer(
    mut value: serde_json::Value,
) -> Result<temet_work_core::offering::Offer, String> {
    if let Some(role) = value
        .get("role")
        .and_then(serde_json::Value::as_str)
        .and_then(|r| Role::parse(r).ok())
    {
        value["role"] = serde_json::to_value(role).map_err(|e| e.to_string())?;
    }
    serde_json::from_value(value).map_err(|e| {
        format!(
            "the offer is JSON with project, role, pattern, change, expects_fix and \
             expects_break: {e}"
        )
    })
}

/// Takes `flag VALUE` out of `args`, wherever it is.
fn take(args: &[String], flag: &str) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = Vec::new();
    let mut value = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == flag {
            let v = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
            value = Some(v.clone());
        } else {
            rest.push(a.clone());
        }
    }
    Ok((rest, value))
}

/// Takes every `flag ISSUE` out of `args`, wherever it is, each ISSUE read as
/// `project#key`.
fn take_issues(args: &[String], flag: &str) -> Result<(Vec<String>, Vec<IssueId>), String> {
    let mut rest = Vec::new();
    let mut issues = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == flag {
            let v = it.next().ok_or_else(|| format!("{flag} needs an issue"))?;
            issues.push(parsed_issue(v)?);
        } else {
            rest.push(a.clone());
        }
    }
    Ok((rest, issues))
}

/// `s` as an issue, or why it is not one.
fn parsed_issue(s: &str) -> Result<IssueId, String> {
    IssueId::parse(s)
        .ok_or_else(|| format!("{s} is not an issue; write project#key, such as radar#44"))
}

/// Takes every `flag N` out of `args`, wherever it is, with each N read as a
/// number counted from 1; `what` says what N counts.
fn take_numbers(
    args: &[String],
    flag: &str,
    what: &str,
) -> Result<(Vec<String>, Vec<usize>), String> {
    let mut rest = Vec::new();
    let mut numbers = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == flag {
            let v = it
                .next()
                .ok_or_else(|| format!("{flag} needs the number of {what}"))?;
            numbers.push(v.parse().map_err(|_| {
                format!("{flag} takes the number of {what}, counted from 1, not {v}")
            })?);
        } else {
            rest.push(a.clone());
        }
    }
    Ok((rest, numbers))
}

/// Reads `choose ISSUE --question TEXT --option TEXT ... --took TEXT --why TEXT
/// --cost COST`, its flags in any order, each flag's text the argument after it. A
/// flag left out reads as empty and a cost left out as none.
fn choose(args: &[String]) -> Result<Command, String> {
    let issue = args
        .get(1)
        .ok_or_else(|| format!("missing ISSUE\n\n{USAGE}"))?;
    let issue = IssueId::parse(issue)
        .ok_or_else(|| format!("{issue} is not an issue; write project#key, such as radar#44"))?;
    let (mut question, mut took, mut why, mut cost) = (None, None, None, None);
    let mut options = Vec::new();
    let mut rest = args.get(2..).unwrap_or_default().iter();
    while let Some(flag) = rest.next() {
        let slot = match flag.as_str() {
            "--option" | "--question" | "--took" | "--why" | "--cost" => flag.as_str(),
            other => {
                return Err(format!(
                    "choose takes --question, --option, --took, --why and --cost, each followed \
                     by its text; {other} is none of them\n\n{USAGE}"
                ));
            }
        };
        let text = rest
            .next()
            .ok_or_else(|| format!("{slot} needs its text"))?
            .clone();
        let once = match slot {
            "--option" => {
                options.push(text);
                continue;
            }
            "--question" => &mut question,
            "--took" => &mut took,
            "--why" => &mut why,
            _ => &mut cost,
        };
        if once.replace(text).is_some() {
            return Err(format!("{slot} is given twice; give it once"));
        }
    }
    Ok(Command::Choose {
        issue,
        question: question.unwrap_or_default(),
        options,
        took: took.unwrap_or_default(),
        why: why.unwrap_or_default(),
        cost,
    })
}

/// Reads `change ISSUE [PROJECT] [--by-commit]`, `ci ISSUE`, `show PROJECT [PATH]
/// [--at ISSUE|COMMIT]` and `search PROJECT PATTERN [--at ISSUE|COMMIT]`, which read
/// code and change nothing; `None` for any other command.
fn reads_code(args: &[String]) -> Option<Result<Command, String>> {
    let name = args.first()?.as_str();
    if !matches!(name, "change" | "ci" | "show" | "search") {
        return None;
    }
    Some(read_code(name, args))
}

fn read_code(name: &str, args: &[String]) -> Result<Command, String> {
    if has_json(args) {
        return Err(json_refused());
    }
    let issue = |s: Option<&String>| {
        let s = s.ok_or_else(|| format!("missing ISSUE\n\n{USAGE}"))?;
        IssueId::parse(s)
            .ok_or_else(|| format!("{s} is not an issue; write project#key, such as radar#44"))
    };
    let rest = args.get(1..).unwrap_or_default();
    match name {
        "change" => {
            let by_commit = rest.iter().any(|a| a == "--by-commit");
            let words: Vec<&String> = rest.iter().filter(|a| *a != "--by-commit").collect();
            if words.len() > 2 {
                return Err(format!(
                    "change takes ISSUE and at most one PROJECT\n\n{USAGE}"
                ));
            }
            Ok(Command::Change {
                issue: issue(words.first().copied())?,
                project: words.get(1).map(|p| ProjectId::new(p.as_str())),
                by_commit,
                hide: Vec::new(),
            })
        }
        "ci" => {
            if rest.len() > 1 {
                return Err(format!("ci takes one ISSUE\n\n{USAGE}"));
            }
            Ok(Command::Ci {
                issue: issue(rest.first())?,
            })
        }
        _ => {
            let (rest, at) = take(rest, "--at")?;
            let project = rest
                .first()
                .ok_or_else(|| format!("missing PROJECT\n\n{USAGE}"))?;
            let project = ProjectId::new(project.as_str());
            let text = rest.get(1..).unwrap_or_default().join(" ");
            let at = at.as_deref().map(At::parse);
            if name == "show" {
                Ok(Command::Show {
                    project,
                    path: text,
                    at,
                })
            } else if text.is_empty() {
                Err(format!("missing PATTERN\n\n{USAGE}"))
            } else {
                Ok(Command::Search {
                    project,
                    pattern: text,
                    at,
                    hide: Vec::new(),
                })
            }
        }
    }
}

/// Reads `refine ISSUE [--title TEXT] [--check TEXT [--proven-by TEXT]]...
/// [--no-checks] [--send]`, each `--proven-by` after the `--check` it proves. A refine
/// that gives none of the flags is refused with the usage.
fn refine(args: &[String]) -> Result<Command, String> {
    use temet_work_core::model::Check;
    let issue = args
        .get(1)
        .ok_or_else(|| format!("missing ISSUE\n\n{USAGE}"))?;
    let issue = IssueId::parse(issue)
        .ok_or_else(|| format!("{issue} is not an issue; write project#key, such as radar#44"))?;
    let (mut title, mut checks, mut none, mut send) = (None, Vec::<Check>::new(), false, false);
    let mut proven = Vec::<bool>::new();
    let mut rest = args.get(2..).unwrap_or_default().iter();
    while let Some(flag) = rest.next() {
        let mut text = || {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs its text"))
        };
        match flag.as_str() {
            "--title" => {
                if title.replace(text()?).is_some() {
                    return Err("--title is given twice; give it once".into());
                }
            }
            "--check" => {
                checks.push(Check::new(text()?, ""));
                proven.push(false);
            }
            "--proven-by" => {
                let text = text()?;
                let (Some(check), Some(given)) = (checks.last_mut(), proven.last_mut()) else {
                    return Err(format!(
                        "--proven-by says what proves the --check before it, and none comes \
                         before it\n\n{USAGE}"
                    ));
                };
                if std::mem::replace(given, true) {
                    return Err(format!(
                        "--proven-by is given twice for the check \"{}\"; give it once",
                        check.done_when
                    ));
                }
                check.proven_by = text;
            }
            "--no-checks" => none = true,
            "--send" => send = true,
            other => {
                return Err(format!(
                    "refine takes --title, --check and --proven-by, each followed by its text, \
                     and --no-checks and --send; {other} is none of them\n\n{USAGE}"
                ));
            }
        }
    }
    if none && !checks.is_empty() {
        return Err(
            "--no-checks removes every check of the person's and --check gives new ones; give \
             one or the other"
                .into(),
        );
    }
    if title.is_none() && checks.is_empty() && !none && !send {
        return Err(format!(
            "refine needs at least one of --title, --check, --no-checks and --send\n\n{USAGE}"
        ));
    }
    Ok(Command::Refine {
        issue,
        title,
        checks: (none || !checks.is_empty()).then_some(checks),
        send,
    })
}

/// Reads the arguments after the program name into a request. `by` is the
/// agent sending it; `read` reads a file. The request carries no secret: the
/// caller adds the one in [`SECRET_VAR`].
pub fn request(
    args: &[String],
    by: Option<String>,
    read: impl Fn(&Path) -> Result<String, String>,
) -> Result<Request, String> {
    request_in_session(args, by, None, read)
}

/// [`request`] for a command typed in the Claude Code session `session`
/// (`CLAUDE_CODE_SESSION_ID`): an issue it files names it and must be in the issue format.
pub fn request_in_session(
    args: &[String],
    by: Option<String>,
    session: Option<String>,
    read: impl Fn(&Path) -> Result<String, String>,
) -> Result<Request, String> {
    let by = by.filter(|b| !b.is_empty()).map(AgentId::new);
    if args.first().is_some_and(|a| a == "choose") {
        if has_json(args) {
            return Err(json_refused());
        }
        return Ok(Request::new(by, choose(args)?));
    }
    if let Some(command) = reads_code(args) {
        return Ok(Request::new(by, command?));
    }
    if args.first().is_some_and(|a| a == "refine") {
        if has_json(args) {
            return Err(json_refused());
        }
        return Ok(Request::new(by, refine(args)?));
    }
    let (args, role) = take_role(args)?;
    let (args, milestone) = take(&args, "--milestone")?;
    let args = args.as_slice();
    let arg = |i: usize, what: &str| {
        args.get(i)
            .map(String::as_str)
            .ok_or_else(|| format!("missing {what}\n\n{USAGE}"))
    };
    let issue = || {
        let s = arg(1, "ISSUE")?;
        IssueId::parse(s)
            .ok_or_else(|| format!("{s} is not an issue; write project#key, such as radar#44"))
    };
    let name = arg(0, "a command")?;
    let json = has_json(args);
    if json && name != "status" {
        return Err(json_refused());
    }
    let command = match name {
        "status" if json => Command::View,
        "status" => Command::Status,
        "issue" => Command::Issue { issue: issue()? },
        "note" => {
            let (rest, kind) = take(args, "--kind")?;
            let (rest, replaces) = take(&rest, "--replaces")?;
            let (rest, id) = take(&rest, "--id")?;
            let (rest, step) = take(&rest, "--step")?;
            let step = step
                .map(|s| {
                    s.parse::<u32>().map_err(|_| {
                        format!(
                            "--step takes the number of a step of the issue, and {s} is not one"
                        )
                    })
                })
                .transpose()?;
            let kind = kind
                .ok_or_else(|| "note needs --kind result, finding, tried or handoff".to_string())?;
            let issue = rest.get(1).map(String::as_str).ok_or("missing ISSUE")?;
            let issue = IssueId::parse(issue).ok_or_else(|| {
                format!("{issue} is not an issue; write project#key, such as radar#44")
            })?;
            let from = rest.get(2).map(String::as_str).ok_or(
                "missing the note's text: give - and send it on standard input, or a FILE",
            )?;
            Command::Note {
                issue,
                id: id.map_or_else(fresh_id, Ok)?,
                kind,
                text: read(Path::new(from))?,
                replaces,
                step,
            }
        }
        "tell" => Command::Tell {
            issue: issue()?,
            role: arg(2, "ROLE")?.to_string(),
            text: read(Path::new(arg(
                3,
                "the message: give - and send it on standard input, or a FILE",
            )?))?,
        },
        "notes" => {
            let (rest, kind) = take(args, "--kind")?;
            let (rest, stage) = take(&rest, "--stage")?;
            let (rest, search) = take(&rest, "--search")?;
            let (rest, project) = take(&rest, "--project")?;
            let (rest, after) = take(&rest, "--after")?;
            let issue = match rest.get(1) {
                Some(s) => Some(IssueId::parse(s).ok_or_else(|| {
                    format!("{s} is not an issue; write project#key, such as radar#44")
                })?),
                None => None,
            };
            Command::Notes {
                issue,
                kind,
                stage,
                search,
                project: project.map(ProjectId::new),
                after,
            }
        }
        "thread" | "timeline" | "decisions" => {
            let (rest, after) = take(args, "--after")?;
            let s = rest.get(1).map(String::as_str).ok_or("missing ISSUE")?;
            let issue = IssueId::parse(s).ok_or_else(|| {
                format!("{s} is not an issue; write project#key, such as radar#44")
            })?;
            if name != "decisions" {
                Command::Timeline { issue, after }
            } else {
                Command::Decisions { issue, after }
            }
        }
        "scores" => {
            let (rest, by) = take(args, "--by")?;
            let (rest, since) = take(&rest, "--since")?;
            if let Some(extra) = rest.get(1) {
                return Err(format!("scores takes --by and --since, not {extra}"));
            }
            let by = by
                .map(|b| temet_work_core::scores::By::parse(&b))
                .transpose()?
                .unwrap_or_default();
            if let Some(date) = &since {
                temet_work_core::scores::since_ms(date, 0)?;
            }
            Command::Scores {
                by: Some(by),
                since,
            }
        }
        "experiments" => {
            if let Some(extra) = args.get(1) {
                return Err(format!("experiments takes nothing, not {extra}"));
            }
            Command::Experiments
        }
        "experiment" => match arg(1, "start")? {
            "start" => Command::ExperimentStart {
                start: Box::new(experiment_start(args, role, &read)?),
            },
            other => return Err(format!("experiment takes start, not {other}\n\n{USAGE}")),
        },
        "cases" => {
            let (rest, case) = take(args, "--case")?;
            let holdout = rest.iter().any(|a| a == "--holdout");
            let rest: Vec<&String> = rest.iter().filter(|a| *a != "--holdout").collect();
            match rest.get(1).map(|s| s.as_str()) {
                Some("build") => Command::BuildCases {
                    project: ProjectId::new(rest.get(2).ok_or("missing PROJECT")?.as_str()),
                },
                Some(p) => Command::Cases {
                    project: ProjectId::new(p),
                    holdout,
                    case,
                    json: false,
                },
                None => return Err("missing PROJECT".into()),
            }
        }
        "closed" => Command::Closed {
            group: GroupId::new(arg(1, "GROUP")?),
        },
        "screen" => Command::Screen {
            agent: AgentId::new(arg(1, "AGENT")?),
        },
        "plan" => Command::Plan {
            issue: issue()?,
            plan: plan(&read(Path::new(arg(2, "FILE")?))?)?,
        },
        "ready" => {
            let (mut pull, mut pulls) = (None, std::collections::BTreeMap::new());
            let mut replies = Vec::new();
            let mut rest = args.get(2..).unwrap_or_default().iter();
            while let Some(a) = rest.next() {
                if a == REPLY {
                    let text = rest
                        .next()
                        .ok_or_else(|| format!("{REPLY} needs the reply's text"))?;
                    replies.push(text.clone());
                    continue;
                }
                match a.split_once('=') {
                    Some((repo, number)) if !repo.is_empty() && !number.is_empty() => {
                        pulls.insert(ProjectId::new(repo), number.to_string());
                    }
                    Some(_) => return Err(format!("{a} is not repo=number")),
                    None if pull.is_none() => pull = Some(a.clone()),
                    None => {
                        return Err(
                            "name one bare pull request number, or repo=number for each".into()
                        );
                    }
                }
            }
            Command::Ready {
                issue: issue()?,
                pull,
                pulls,
                replies,
            }
        }
        "review" => {
            let (rest, failed) = take_numbers(
                args,
                FAILED,
                "a check, in the plan's order, that does not hold",
            )?;
            let (rest, open) = take_numbers(
                &rest,
                OPEN,
                "a point of the round before, in its order, still not dealt with",
            )?;
            let verdict = rest
                .get(2)
                .map(String::as_str)
                .ok_or_else(|| format!("missing approve or block\n\n{USAGE}"))?;
            Command::Review {
                issue: issue()?,
                verdict: match verdict {
                    "approve" => Verdict::Approve,
                    "block" => Verdict::Block {
                        points: rest.get(3..).unwrap_or_default().to_vec(),
                    },
                    other => return Err(format!("review takes approve or block, not {other}")),
                },
                failed,
                open,
            }
        }
        "move" => Command::Move {
            issue: issue()?,
            stage: StageWord::parse(arg(2, "STAGE")?)?,
        },
        "hold" => Command::Hold,
        "resume" => Command::Resume,
        "stop" | "start" if args.len() != 2 => {
            let what = if name == "stop" { "AGENT" } else { "ISSUE" };
            return Err(format!("{name} takes exactly one {what}\n\n{USAGE}"));
        }
        "stop" => Command::Stop {
            agent: AgentId::new(arg(1, "AGENT")?),
        },
        "start" => Command::Start { issue: issue()? },
        "assign" => Command::Assign {
            issue: issue()?,
            agent: AgentId::new(arg(2, "AGENT")?),
        },
        "unassign" => Command::Unassign {
            issue: issue()?,
            agent: AgentId::new(arg(2, "AGENT")?),
        },
        "rule" => Command::Rule {
            issue: issue()?,
            approve: match arg(2, "approve or fix")? {
                "approve" => true,
                "fix" => false,
                other => return Err(format!("rule takes approve or fix, not {other}")),
            },
            reason: args.get(3..).unwrap_or_default().join(" "),
        },
        "overturn" => {
            let number = |i: usize, what: &str| {
                let s = arg(i, what)?;
                s.parse::<usize>().map_err(|_| {
                    format!("{s} is not a number; {what} is the number `status` lists")
                })
            };
            Command::Overturn {
                decision: DecisionId(number(1, "DECISION")? as u64),
                option: number(2, "OPTION")?,
                reason: args.get(3..).unwrap_or_default().join(" "),
            }
        }
        "proposal" => {
            let rule = {
                let s = arg(1, "RULE")?;
                RuleId(s.parse().map_err(|_| {
                    format!("{s} is not a rule number; `status` lists them under Rules")
                })?)
            };
            match arg(2, "keep, drop or trial")? {
                "keep" => Command::Proposal { rule, keep: true },
                "drop" => Command::Proposal { rule, keep: false },
                "trial" => Command::Trial { rule },
                other => {
                    return Err(format!("proposal takes keep, drop or trial, not {other}"));
                }
            }
        }
        "set" => Command::Set {
            target: Target::parse(arg(1, "TARGET")?),
            role,
            key: arg(2, "KEY")?.to_string(),
            value: {
                arg(3, "VALUE")?;
                args[3..].join(" ")
            },
        },
        "unset" => Command::Unset {
            target: Target::parse(arg(1, "TARGET")?),
            role,
            key: arg(2, "KEY")?.to_string(),
        },
        "settings" => Command::Settings {
            target: Target::parse(arg(1, "TARGET")?),
            role,
        },
        "file" => {
            let (rest, depends_on) = take_issues(args, "--depends-on")?;
            let arg = |i: usize, what: &str| {
                rest.get(i)
                    .map(String::as_str)
                    .ok_or_else(|| format!("missing {what}\n\n{USAGE}"))
            };
            Command::File {
                project: ProjectId::new(arg(1, "PROJECT")?),
                title: arg(2, "TITLE")?.to_string(),
                body: body_filed_by(
                    &match arg(3, "BODY")? {
                        "-" => read(Path::new("-"))?,
                        _ => rest[3..].join(" "),
                    },
                    session.as_deref(),
                )
                .map_err(|why| format!("{why} (see .github/ISSUE_TEMPLATE/work.md)"))?,
                milestone,
                depends_on,
            }
        }
        "depend" => {
            let issue = issue()?;
            let on = args
                .get(2..)
                .unwrap_or_default()
                .iter()
                .map(|s| parsed_issue(s))
                .collect::<Result<Vec<_>, _>>()?;
            if on.is_empty() {
                return Err(format!(
                    "missing ON, the issue {issue} waits for\n\n{USAGE}"
                ));
            }
            Command::Depend { issue, on }
        }
        "investigated" => Command::Investigated {
            group: GroupId::new(arg(1, "GROUP")?),
        },
        "offer" => {
            if let Some(extra) = args.get(2) {
                return Err(format!("offer takes one FILE, not also {extra}"));
            }
            let text = read(Path::new(arg(1, "FILE")?))?;
            let value =
                serde_json::from_str(&text).map_err(|e| format!("the offer is not JSON: {e}"))?;
            Command::Offer {
                offer: Box::new(offer(value)?),
            }
        }
        "analysed" => Command::Analysed {
            group: GroupId::new(arg(1, "GROUP")?),
        },
        "offerings" => {
            if let Some(extra) = args.get(1) {
                return Err(format!("offerings takes nothing, not {extra}"));
            }
            Command::Offerings
        }
        "offering" => match arg(1, "overturn")? {
            "overturn" => {
                let s = arg(2, "ID")?;
                let id = s.parse::<u64>().map_err(|_| {
                    format!("{s} is not an offering's number; `temet-work offerings` lists them")
                })?;
                let gate = temet_work_core::offering::Gate::parse(arg(3, "GATE")?)?;
                let reason = args.get(4..).unwrap_or_default().join(" ");
                if reason.trim().is_empty() {
                    return Err(format!("missing REASON\n\n{USAGE}"));
                }
                Command::OverturnOffering {
                    id: temet_work_core::ids::OfferingId(id),
                    gate,
                    reason,
                }
            }
            other => return Err(format!("offering takes overturn, not {other}\n\n{USAGE}")),
        },
        "steps" => {
            let (rest, project) = take(args, "--project")?;
            let open = rest.iter().any(|a| a == "--open");
            let rest: Vec<&String> = rest.iter().filter(|a| *a != "--open").collect();
            let issue = rest.get(1).map(|s| parsed_issue(s)).transpose()?;
            if let Some(extra) = rest.get(2) {
                return Err(format!("steps takes one ISSUE, not also {extra}"));
            }
            match (issue, project) {
                (Some(issue), None) => Command::Steps {
                    issue: Some(issue),
                    project: None,
                    open,
                },
                (None, Some(p)) => Command::Steps {
                    issue: None,
                    project: Some(ProjectId::new(p)),
                    open,
                },
                _ => {
                    return Err(format!(
                        "steps takes one ISSUE, or --project PROJECT\n\n{USAGE}"
                    ));
                }
            }
        }
        "corpus" => corpus(args, &read)?,
        "text" => {
            if let Some(extra) = args.get(3) {
                return Err(format!("text takes PROJECT and KEY, not also {extra}"));
            }
            Command::Text {
                project: ProjectId::new(arg(1, "PROJECT")?),
                key: arg(2, "KEY")?.to_string(),
            }
        }
        other => return Err(format!("no command {other}\n\n{USAGE}")),
    };
    Ok(Request::new(by, command))
}

/// `s` as a gate's number, written `N` or `gate-N`.
pub fn gate_id(s: &str) -> Result<temet_work_core::ids::GateId, String> {
    s.strip_prefix("gate-")
        .unwrap_or(s)
        .parse::<u64>()
        .map(temet_work_core::ids::GateId)
        .map_err(|_| format!("{s} is not a gate; `temet-work corpus` lists them as gate-N"))
}

/// The `corpus` forms the command line runs itself, with more than one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CorpusLocal {
    /// `corpus near GATE`.
    Near(temet_work_core::ids::GateId),
    /// `corpus apply GATE [--machine NAME]`: the machine as the daemon names it, when given.
    Apply(temet_work_core::ids::GateId, Option<String>),
}

/// The `corpus near` or `corpus apply` form `args` give; none for any other command.
pub fn corpus_local(args: &[String]) -> Option<Result<CorpusLocal, String>> {
    if args.first().map(String::as_str) != Some("corpus") {
        return None;
    }
    let which = args.get(1).map(String::as_str);
    if !matches!(which, Some("near" | "apply")) {
        return None;
    }
    let name = which.unwrap_or_default();
    Some(match (name, args.get(2..).unwrap_or_default()) {
        ("near", [gate]) => gate_id(gate).map(CorpusLocal::Near),
        ("apply", [gate]) => gate_id(gate).map(|g| CorpusLocal::Apply(g, None)),
        ("apply", [gate, flag, machine]) if flag == "--machine" && !machine.is_empty() => {
            gate_id(gate).map(|g| CorpusLocal::Apply(g, Some(machine.clone())))
        }
        ("apply", _) => Err(format!(
            "corpus apply takes one GATE and --machine NAME\n\n{USAGE}"
        )),
        _ => Err(format!("corpus {name} takes one GATE\n\n{USAGE}")),
    })
}

/// Reads `corpus [GATE]`, `corpus report GATE FILE`, `corpus resolve GATE N REASON` and
/// `corpus propose ...`; the report goes without its near passages, which the caller adds.
fn corpus(
    args: &[String],
    read: &impl Fn(&Path) -> Result<String, String>,
) -> Result<Command, String> {
    let rest = args.get(1..).unwrap_or_default();
    let gate = |i: usize| {
        rest.get(i)
            .ok_or_else(|| format!("missing GATE\n\n{USAGE}"))
            .and_then(|s| gate_id(s))
    };
    match rest.first().map(String::as_str) {
        None => Ok(Command::Corpus { gate: None }),
        Some("report") => {
            if let Some(extra) = rest.get(3) {
                return Err(format!(
                    "corpus report takes GATE and FILE, not also {extra}"
                ));
            }
            let file = rest
                .get(2)
                .ok_or_else(|| format!("missing FILE\n\n{USAGE}"))?;
            Ok(Command::CorpusReport {
                gate: gate(1)?,
                conflicts: crate::corpus_report::parse(&read(Path::new(file))?)?,
                near: Vec::new(),
            })
        }
        Some("resolve") => {
            let s = rest.get(2).ok_or_else(|| format!("missing N\n\n{USAGE}"))?;
            let conflict = s.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| {
                format!("{s} is not a conflict's number, counted from 1 as the gate's page shows")
            })?;
            let reason = rest.get(3..).unwrap_or_default().join(" ");
            if reason.trim().is_empty() {
                return Err(format!("missing REASON\n\n{USAGE}"));
            }
            Ok(Command::CorpusResolve {
                gate: gate(1)?,
                conflict,
                reason,
            })
        }
        Some("propose") => propose(rest.get(1..).unwrap_or_default(), read),
        Some(which @ ("near" | "apply")) => Err(format!(
            "corpus {which} takes one GATE and runs in the command line, not in the daemon"
        )),
        Some(_) if rest.len() == 1 => Ok(Command::Corpus {
            gate: Some(gate(0)?),
        }),
        Some(other) => Err(format!(
            "corpus takes GATE, near, report, resolve, propose or apply, not {other}\n\n{USAGE}"
        )),
    }
}

/// `s` as a piece's scope: `work:PROJECT`, `config:MACHINE:FOLDER` or `rules`.
fn piece_scope(s: &str) -> Result<temet_work_core::gate::PieceScope, String> {
    use temet_work_core::gate::PieceScope;
    let mut parts = s.splitn(3, ':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("work"), Some(p), None) if !p.is_empty() => Ok(PieceScope::Work(ProjectId::new(p))),
        (Some("config"), Some(m), Some(f)) if !m.is_empty() && !f.is_empty() => Ok(
            PieceScope::Config(temet_work_core::ids::MachineId::new(m), f.to_string()),
        ),
        (Some("rules"), None, None) => Ok(PieceScope::Rules),
        _ => Err(format!(
            "{s} is not a scope; write work:PROJECT, config:MACHINE:FOLDER or rules"
        )),
    }
}

/// Reads `--why TEXT` and each `--file SCOPE PATH FILE`, `--remove SCOPE PATH` and
/// `--stages PROJECT FILE` of `corpus propose`, in any order.
fn propose(
    args: &[String],
    read: &impl Fn(&Path) -> Result<String, String>,
) -> Result<Command, String> {
    use temet_work_core::gate::{PieceKey, PieceScope, ProposedText};
    let mut why = None;
    let mut texts = Vec::new();
    let mut it = args.iter();
    let value = |it: &mut std::slice::Iter<String>, flag: &str, what: &str| {
        it.next()
            .cloned()
            .ok_or_else(|| format!("{flag} needs {what}\n\n{USAGE}"))
    };
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--why" => {
                if why.replace(value(&mut it, "--why", "its text")?).is_some() {
                    return Err("--why is given twice; give it once".into());
                }
            }
            "--file" => {
                let scope = piece_scope(&value(&mut it, "--file", "SCOPE PATH FILE")?)?;
                let path = value(&mut it, "--file", "SCOPE PATH FILE")?;
                let file = value(&mut it, "--file", "SCOPE PATH FILE")?;
                texts.push(ProposedText {
                    piece: PieceKey { scope, path },
                    text: Some(read(Path::new(&file))?),
                });
            }
            "--remove" => {
                let scope = piece_scope(&value(&mut it, "--remove", "SCOPE PATH")?)?;
                let path = value(&mut it, "--remove", "SCOPE PATH")?;
                texts.push(ProposedText {
                    piece: PieceKey { scope, path },
                    text: None,
                });
            }
            "--stages" => {
                let project = value(&mut it, "--stages", "PROJECT FILE")?;
                let file = value(&mut it, "--stages", "PROJECT FILE")?;
                let text = read(Path::new(&file))?;
                serde_json::from_str::<Vec<serde_json::Value>>(&text).map_err(|e| {
                    format!("--stages takes a file holding a JSON list of stages: {e}")
                })?;
                texts.push(ProposedText {
                    piece: PieceKey {
                        scope: PieceScope::Stages(ProjectId::new(project)),
                        path: "stages".into(),
                    },
                    text: Some(text),
                });
            }
            other => {
                return Err(format!(
                    "corpus propose takes --why, --file, --remove and --stages, not {other}\n\n{USAGE}"
                ));
            }
        }
    }
    let why = why
        .filter(|w| !w.trim().is_empty())
        .ok_or_else(|| format!("corpus propose needs --why TEXT\n\n{USAGE}"))?;
    if texts.is_empty() {
        return Err(format!(
            "corpus propose needs at least one --file, --remove or --stages\n\n{USAGE}"
        ));
    }
    Ok(Command::Propose { texts, why })
}

/// What one request to the daemon answered, for the `corpus` forms the command line runs.
pub type Ask<'a> = dyn FnMut(Command) -> Result<temet_work_core::Reply, String> + 'a;

/// The corpora a gate is checked against: each as (path, text key) pairs, by project.
pub type Corpora = Vec<(ProjectId, Vec<(String, String)>)>;

/// A gate's record, its corpora and every project the daemon holds, read with
/// `corpus GATE`.
pub fn gate_record(
    ask: &mut Ask<'_>,
    gate: temet_work_core::ids::GateId,
) -> Result<(temet_work_core::gate::Gate, Corpora, Vec<ProjectId>), String> {
    use temet_work_core::Reply;
    match ask(Command::Corpus { gate: Some(gate) })? {
        Reply::Gate {
            gate,
            corpora,
            projects,
            ..
        } => Ok((*gate, corpora, projects)),
        Reply::Refused { why } => Err(format!("refused: {why}")),
        _ => Err("the daemon does not answer corpus GATE with the gate's record".into()),
    }
}

/// The text kept under `key` in `project`, read with `text`.
pub fn kept_text(ask: &mut Ask<'_>, project: &ProjectId, key: &str) -> Result<String, String> {
    use temet_work_core::Reply;
    match ask(Command::Text {
        project: project.clone(),
        key: key.to_string(),
    })? {
        Reply::Text { text: Some(t), .. } => Ok(t),
        Reply::Text { text: None, .. } => Err(format!("no text is kept under {key} in {project}")),
        Reply::Refused { why } => Err(format!("refused: {why}")),
        _ => Err(format!(
            "the daemon does not answer text {project} {key} with a text"
        )),
    }
}

/// The text kept under `key` in the first of `projects` that keeps it: a text is kept under
/// the project whose start first showed it, which need not be the gate's.
pub fn kept_text_in(
    ask: &mut Ask<'_>,
    projects: &[ProjectId],
    key: &str,
) -> Result<String, String> {
    use temet_work_core::Reply;
    for project in projects {
        match ask(Command::Text {
            project: project.clone(),
            key: key.to_string(),
        })? {
            Reply::Text { text: Some(t), .. } => return Ok(t),
            Reply::Text { text: None, .. } => {}
            Reply::Refused { why } => return Err(format!("refused: {why}")),
            _ => {
                return Err(format!(
                    "the daemon does not answer text {project} {key} with a text"
                ));
            }
        }
    }
    let names: Vec<String> = projects.iter().map(ToString::to_string).collect();
    Err(format!(
        "no text is kept under {key} in {}",
        names.join(", ")
    ))
}

/// The passages of `gate`'s changed texts close to a passage of the corpora it is checked
/// against, each pair once.
pub fn near(
    ask: &mut Ask<'_>,
    gate: temet_work_core::ids::GateId,
) -> Result<Vec<temet_work_core::gate::NearDuplicate>, String> {
    let (record, corpora, _) = gate_record(ask, gate)?;
    let mut changed = Vec::new();
    for change in &record.changes {
        if let Some(after) = &change.after {
            changed.push((
                change.piece.path.clone(),
                kept_text(ask, &record.project, &after.key)?,
            ));
        }
    }
    let mut found = Vec::new();
    for (project, pieces) in &corpora {
        let mut corpus = Vec::new();
        for (path, key) in pieces {
            corpus.push((path.clone(), kept_text(ask, project, key)?));
        }
        for pair in temet_work_core::gate::near_duplicates(&changed, &corpus) {
            if !found.contains(&pair) {
                found.push(pair);
            }
        }
    }
    Ok(found)
}

/// The lines `corpus near` prints for `pairs`.
pub fn near_text(pairs: &[temet_work_core::gate::NearDuplicate]) -> String {
    if pairs.is_empty() {
        return "no near passages".into();
    }
    pairs
        .iter()
        .map(|p| {
            format!(
                "{}:{} is close to {}:{} ({}.{:03} alike)",
                p.a.path,
                p.a.line,
                p.b.path,
                p.b.line,
                p.similarity_milli / 1000,
                p.similarity_milli % 1000
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs `corpus near` or `corpus apply` through `ask`, with `home` for a config folder
/// written from `~`; returns what to print. `apply` writes the files of the machine it
/// names, else of [`temet_work_core::world::LOCAL`], the daemon's own.
pub fn run_corpus_local(
    local: CorpusLocal,
    home: &Path,
    ask: &mut Ask<'_>,
) -> Result<String, String> {
    match local {
        CorpusLocal::Near(gate) => near(ask, gate).map(|pairs| near_text(&pairs)),
        CorpusLocal::Apply(gate, machine) => {
            let machine = machine.as_deref().unwrap_or(temet_work_core::world::LOCAL);
            let (record, corpora, all) = gate_record(ask, gate)?;
            let mut projects = vec![record.project.clone()];
            for p in corpora.into_iter().map(|(p, _)| p).chain(all) {
                if !projects.contains(&p) {
                    projects.push(p);
                }
            }
            let ask = std::cell::RefCell::new(ask);
            let lines = crate::corpus_apply::apply(&record, machine, home, |r| {
                match record.texts.get(&r.key) {
                    Some(t) => Ok(t.clone()),
                    None => kept_text_in(&mut **ask.borrow_mut(), &projects, &r.key),
                }
            })?;
            Ok(lines.join("\n"))
        }
    }
}

/// A new note's id: a version 7 UUID, the milliseconds since 1970 in its first
/// six bytes and the system's random source in the rest, so ids sort by when
/// they were made.
pub(crate) fn fresh_id() -> Result<String, String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("making the note's id: {e}"))?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("making the note's id: {e}"))?
        .as_millis();
    b[..6].copy_from_slice(&ms.to_be_bytes()[10..]);
    b[6] = (b[6] & 0x0f) | 0x70;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn a_session_filing_names_itself_and_needs_the_issue_format() {
        let line = args("file ankh-morpork/watch Wind-WATCH-12 -");
        let body = "## What it is for\nSam Vimes\n## What changes\n- z\n## Done when\n- x\n## Out of scope\n- y\n";
        let filed = |session: Option<&str>, text: &'static str| {
            request_in_session(&line, None, session.map(String::from), |_| Ok(text.into()))
                .map(|r| r.command)
        };
        assert!(matches!(
            filed(Some("s-9"), body),
            Ok(Command::File { body: b, .. }) if b == format!("Filed by session s-9.\n\n{body}")
        ));
        assert!(
            filed(Some("s-9"), "Wind it").is_err_and(|why| why.contains("## Done when")
                && why.contains(".github/ISSUE_TEMPLATE/work.md"))
        );
        assert!(matches!(
            filed(None, "Wind it"),
            Ok(Command::File { body: b, .. }) if b == "Wind it"
        ));
    }

    fn no_files(_: &Path) -> Result<String, String> {
        Err("no files in this test".into())
    }

    #[test]
    fn thread_reuses_the_paginated_timeline_command_and_cache_key() {
        let words = |name: &str| [name, "watch#12", "--after", "51"].map(str::to_owned);
        let thread = request(&words("thread"), None, no_files).unwrap();
        let timeline = request(&words("timeline"), None, no_files).unwrap();
        assert_eq!(thread, timeline);
        assert_eq!(
            crate::history::key(&thread.command),
            crate::history::key(&timeline.command)
        );
        assert!(request(&["thread".into(), "invalid".into()], None, no_files).is_err());
    }

    #[test]
    fn experiment_start_reads_its_variant_and_experiments_reads_nothing() {
        use temet_work_core::experiment::{Better, Origin, Variant};
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let files = |p: &Path| match p.to_str() {
            Some("brief.md") => Ok("Lock the gate at dusk.".to_string()),
            Some("stages.json") => Ok(r#"[{"name": "plan"}]"#.to_string()),
            Some("replay.json") => Ok(
                r#"[{"measure": "rounds", "difference": -800, "low": -1200, "high": -400}]"#
                    .to_string(),
            ),
            _ => Err("no such file".to_string()),
        };
        let read = |words: &[&str]| request(&line(words), None, files).map(|r| r.command);
        assert_eq!(read(&["experiments"]), Ok(Command::Experiments));
        assert!(read(&["experiments", "watch"]).is_err());
        let base = [
            "experiment",
            "start",
            "watch",
            "--share",
            "50",
            "--score",
            "rounds",
            "--better",
            "lower",
            "--issues",
            "5",
        ];
        let start = |extra: &[&str]| {
            let words: Vec<&str> = base.iter().chain(extra).copied().collect();
            match read(&words) {
                Ok(Command::ExperimentStart { start }) => Ok(*start),
                Ok(other) => panic!("{other:?}"),
                Err(e) => Err(e),
            }
        };
        let s = start(&[
            "--brief",
            "brief.md",
            "--spend",
            "900",
            "--cost-percent",
            "120",
        ])
        .expect("read");
        assert_eq!(s.project, ProjectId::new("watch"));
        assert_eq!((s.share, s.size, s.judge.better), (50, 5, Better::Lower));
        assert_eq!(
            s.variant,
            Variant::Brief {
                role: Role::Author,
                text: "Lock the gate at dusk.".into()
            }
        );
        assert_eq!(
            (s.budget.spend_cents, s.budget.cost_percent),
            (Some(900), Some(120))
        );
        assert_eq!(s.origin, Origin::Person("person".into()));
        let s = start(&[
            "--stages",
            "stages.json",
            "--gate",
            "gate-7",
            "--replay",
            "replay.json",
        ])
        .expect("read");
        assert!(matches!(s.variant, Variant::Stages { ref stages } if stages.len() == 1));
        assert_eq!(s.origin, Origin::Gate("gate-7".into()));
        assert_eq!(s.replay.len(), 1);
        let s = start(&["--role", "reviewer", "--model", "opus"]).expect("read");
        assert_eq!(
            s.variant,
            Variant::Agent {
                role: Role::Reviewer,
                runtime: None,
                model: Some("opus".into()),
                effort: None
            }
        );
        assert!(start(&[]).is_err(), "no variant");
        assert!(
            start(&["--brief", "brief.md", "--corpus", "night"]).is_err(),
            "two"
        );
        assert!(start(&["--corpus", "night", "--replay", "replay.json"]).is_err());
        assert!(read(&["experiment", "stop", "watch"]).is_err());
    }

    #[test]
    fn scores_reads_its_grouping_and_start_day() {
        use temet_work_core::scores::By;
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let read = |words: &[&str]| request(&line(words), None, no_files).map(|r| r.command);
        assert_eq!(
            read(&["scores"]),
            Ok(Command::Scores {
                by: Some(By::Stage),
                since: None,
            })
        );
        assert_eq!(
            read(&["scores", "--by", "corpus", "--since", "2026-12-01"]),
            Ok(Command::Scores {
                by: Some(By::Corpus),
                since: Some("2026-12-01".into()),
            })
        );
        assert!(read(&["scores", "--by", "seat"]).is_err());
        assert!(read(&["scores", "--since", "1 Dec"]).is_err());
        assert!(read(&["scores", "watch#12"]).is_err());
    }

    #[test]
    fn change_show_search_and_ci_read_their_issue_project_and_point() {
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let read = |words: &[&str]| request(&line(words), None, no_files).map(|r| r.command);
        assert_eq!(
            read(&["change", "watch#12"]),
            Ok(Command::Change {
                issue: IssueId::new("watch", "12"),
                project: None,
                by_commit: false,
                hide: Vec::new(),
            })
        );
        assert_eq!(
            read(&["change", "city#12", "--by-commit", "guild"]),
            Ok(Command::Change {
                issue: IssueId::new("city", "12"),
                project: Some(ProjectId::new("guild")),
                by_commit: true,
                hide: Vec::new(),
            })
        );
        assert_eq!(
            read(&["ci", "watch#12"]),
            Ok(Command::Ci {
                issue: IssueId::new("watch", "12")
            })
        );
        assert_eq!(
            read(&["show", "watch", "src/rota.rs"]),
            Ok(Command::Show {
                project: ProjectId::new("watch"),
                path: "src/rota.rs".into(),
                at: None,
            })
        );
        assert_eq!(
            read(&["show", "watch", "src/", "--at", "watch#12"]),
            Ok(Command::Show {
                project: ProjectId::new("watch"),
                path: "src/".into(),
                at: Some(At::Issue(IssueId::new("watch", "12"))),
            })
        );
        assert_eq!(
            read(&["search", "watch", "--at", "1a2b3c4d", "fn rota", "--json"]),
            Ok(Command::Search {
                project: ProjectId::new("watch"),
                pattern: "fn rota --json".into(),
                at: Some(At::Commit("1a2b3c4d".into())),
                hide: Vec::new(),
            })
        );
        for (words, refused) in [
            (&["change"][..], "missing ISSUE"),
            (&["change", "watch"][..], "watch is not an issue"),
            (&["change", "watch#12", "a", "b"][..], "at most one PROJECT"),
            (
                &["change", "watch#12", "--json"][..],
                "--json goes with status and replay only",
            ),
            (&["ci", "watch#12", "watch#13"][..], "ci takes one ISSUE"),
            (&["show"][..], "missing PROJECT"),
            (&["search", "watch"][..], "missing PATTERN"),
            (
                &["search", "--json", "watch", "x"][..],
                "--json goes with status and replay only",
            ),
            (&["show", "watch", "x", "--at"][..], "--at needs a value"),
        ] {
            let why = read(words).expect_err("refused");
            assert!(why.contains(refused), "{words:?}: {why}");
        }
    }

    #[test]
    fn move_reads_an_issue_and_one_of_the_views_stage_words() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("move radar#1 ready"),
            Ok(Command::Move {
                issue: IssueId::new("radar", "1"),
                stage: StageWord::Ready,
            })
        );
        assert_eq!(
            read("move radar#1 in_review"),
            Ok(Command::Move {
                issue: IssueId::new("radar", "1"),
                stage: StageWord::InReview,
            })
        );
        assert_eq!(
            read("move radar#1 sideways"),
            Err(
                "no stage sideways; the stages are new, refining, ready, working, in_review, \
                 fixing, arbitration, merging, done"
                    .into()
            )
        );
        assert!(read("move radar#1").is_err_and(|e| e.starts_with("missing STAGE")));
        assert!(read("move radar ready").is_err_and(|e| e.contains("not an issue")));
        assert!(
            read("move radar#1 new --json").is_err(),
            "--json goes with status and replay only"
        );
        assert!(USAGE.contains("temet-work move ISSUE STAGE"));
    }

    #[test]
    fn refine_reads_its_title_checks_proofs_and_send_in_one_command() {
        use temet_work_core::model::Check;
        let read = |line: &[&str]| {
            let line: Vec<String> = line.iter().map(ToString::to_string).collect();
            request(&line, None, no_files).map(|r| r.command)
        };
        assert_eq!(
            read(&[
                "refine",
                "ankh#1",
                "--check",
                "the gate shuts at dusk",
                "--proven-by",
                "the dusk test",
                "--title",
                "The gate --send shuts",
                "--check",
                "--json",
                "--send",
            ]),
            Ok(Command::Refine {
                issue: IssueId::new("ankh", "1"),
                title: Some("The gate --send shuts".into()),
                checks: Some(vec![
                    Check::new("the gate shuts at dusk", "the dusk test"),
                    Check::new("--json", ""),
                ]),
                send: true,
            })
        );
        assert_eq!(
            read(&["refine", "ankh#1", "--no-checks"]),
            Ok(Command::Refine {
                issue: IssueId::new("ankh", "1"),
                title: None,
                checks: Some(vec![]),
                send: false,
            })
        );
        assert_eq!(
            read(&["refine", "ankh#1", "--send"]),
            Ok(Command::Refine {
                issue: IssueId::new("ankh", "1"),
                title: None,
                checks: None,
                send: true,
            })
        );
        for (line, says) in [
            (&["refine", "ankh#1"][..], "needs at least one of --title"),
            (
                &["refine", "ankh#1", "--proven-by", "a test"][..],
                "none comes before it",
            ),
            (
                &[
                    "refine",
                    "ankh#1",
                    "--check",
                    "a",
                    "--proven-by",
                    "b",
                    "--proven-by",
                    "c",
                ][..],
                "--proven-by is given twice",
            ),
            (
                &["refine", "ankh#1", "--no-checks", "--check", "a"][..],
                "one or the other",
            ),
            (
                &["refine", "ankh#1", "--title"][..],
                "--title needs its text",
            ),
            (
                &["refine", "ankh#1", "--title", "a", "--title", "b"][..],
                "given twice",
            ),
            (
                &["refine", "ankh#1", "--keep"][..],
                "--keep is none of them",
            ),
            (&["refine"][..], "missing ISSUE"),
            (&["refine", "ankh"][..], "ankh is not an issue"),
            (
                &["refine", "--json", "ankh#1", "--send"][..],
                "--json goes with status and replay only",
            ),
        ] {
            let why = read(line).expect_err("refused");
            assert!(why.contains(says), "{line:?}: {why}");
        }
        for line in [
            &["refine", "ankh#1"][..],
            &["refine", "ankh#1", "--proven-by", "x"][..],
        ] {
            assert!(
                read(line).expect_err("refused").ends_with(USAGE),
                "{line:?}"
            );
        }
        assert!(USAGE.contains("temet-work refine ISSUE [--title TEXT]"));
    }

    #[test]
    fn hold_and_resume_are_read_with_no_arguments() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(read("hold"), Ok(Command::Hold));
        assert_eq!(read("resume"), Ok(Command::Resume));
        assert!(
            read("hold --json").is_err(),
            "--json goes with status and replay only"
        );
        assert!(USAGE.contains("temet-work hold ") && USAGE.contains("temet-work resume "));
    }

    #[test]
    fn stop_and_start_each_take_exactly_one_argument_and_are_in_the_usage() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("stop author-3"),
            Ok(Command::Stop {
                agent: AgentId::new("author-3")
            })
        );
        assert_eq!(
            read("start ankh#1"),
            Ok(Command::Start {
                issue: IssueId::new("ankh", "1")
            })
        );
        for line in [
            "stop",
            "stop author-3 reviewer-1",
            "start",
            "start ankh#1 ankh#2",
        ] {
            let why = read(line).expect_err(line);
            assert!(why.contains("takes exactly one"), "{line}: {why}");
        }
        assert!(read("start ankh").is_err(), "an issue is project#key");
        assert!(read("stop author-3 --json").is_err());
        assert!(
            USAGE.contains("temet-work stop AGENT ") && USAGE.contains("temet-work start ISSUE ")
        );
    }

    #[test]
    fn assign_and_unassign_read_an_issue_and_an_agent() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("assign watch#12 reviewer-4"),
            Ok(Command::Assign {
                issue: IssueId::new("watch", "12"),
                agent: AgentId::new("reviewer-4"),
            })
        );
        assert_eq!(
            read("unassign watch#12 author-2"),
            Ok(Command::Unassign {
                issue: IssueId::new("watch", "12"),
                agent: AgentId::new("author-2"),
            })
        );
        let missing = read("assign watch#12").expect_err("no agent");
        assert!(missing.starts_with("missing AGENT"), "{missing}");
        assert!(
            read("unassign reviewer-4 watch#12").is_err(),
            "the issue comes first"
        );
        assert!(read("assign watch#12 reviewer-4 --json").is_err());
        assert!(
            USAGE.contains("temet-work assign ISSUE AGENT ")
                && USAGE.contains("temet-work unassign ISSUE AGENT ")
        );
    }

    #[test]
    fn ready_reads_a_bare_number_or_repo_number_pairs() {
        let ready = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            ready("ready guild#GLD-1 ui=12 api=34"),
            Ok(Command::Ready {
                issue: IssueId::new("guild", "GLD-1"),
                pull: None,
                pulls: [
                    (ProjectId::new("ui"), "12".to_string()),
                    (ProjectId::new("api"), "34".to_string())
                ]
                .into(),
                replies: Vec::new(),
            })
        );
        assert_eq!(
            ready("ready ankh#1 57"),
            Ok(Command::Ready {
                issue: IssueId::new("ankh", "1"),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: Vec::new(),
            })
        );
        assert!(ready("ready ankh#1 57 58").is_err());
        assert!(ready("ready ankh#1 ui=").is_err());
    }

    #[test]
    fn ready_takes_a_reply_after_each_reply_flag_and_json_in_one_is_a_word() {
        let words = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let ready = |line: &[&str]| request(&words(line), None, no_files).map(|r| r.command);
        assert_eq!(
            ready(&[
                "ready",
                "ankh#1",
                "--reply",
                "added a test for a stopped clock",
                "57",
                "--reply",
                "--json stays as it was",
            ]),
            Ok(Command::Ready {
                issue: IssueId::new("ankh", "1"),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: vec![
                    "added a test for a stopped clock".into(),
                    "--json stays as it was".into()
                ],
            })
        );
        assert!(
            ready(&["ready", "ankh#1", "--reply"])
                .is_err_and(|e| e.contains("needs the reply's text"))
        );
        assert!(ready(&["ready", "ankh#1", "--json", "--reply", "x"]).is_err());
    }

    /// The words of `author-1`'s choice of the pigeon, with `cost` after it when given.
    fn choose_words(cost: Option<&str>) -> Vec<String> {
        let mut words = vec![
            "choose",
            "ankh#1",
            "--question",
            "Which way does the clacks message go?",
            "--option",
            "clacks",
            "--option",
            "pigeon",
            "--option",
            "Post Office",
            "--took",
            "pigeon",
            "--why",
            "the towers are down",
        ];
        if let Some(cost) = cost {
            words.extend(["--cost", cost]);
        }
        words.into_iter().map(String::from).collect()
    }

    /// The choice [`choose_words`] reads into.
    pub(crate) fn pigeon(cost: Option<&str>) -> Command {
        Command::Choose {
            issue: IssueId::new("ankh", "1"),
            question: "Which way does the clacks message go?".into(),
            options: vec!["clacks".into(), "pigeon".into(), "Post Office".into()],
            took: "pigeon".into(),
            why: "the towers are down".into(),
            cost: cost.map(String::from),
        }
    }

    #[test]
    fn choose_reads_each_option_and_a_missing_cost_as_none() {
        let r = request(
            &choose_words(Some("medium")),
            Some("author-1".into()),
            no_files,
        )
        .expect("request");
        assert_eq!(r.by, Some(AgentId::new("author-1")));
        assert_eq!(r.command, pigeon(Some("medium")));
        let r = request(&choose_words(None), Some("author-1".into()), no_files).expect("request");
        assert_eq!(r.command, pigeon(None));
    }

    #[test]
    fn a_chooses_texts_are_whatever_follows_each_flag() {
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let choose = |words: &[&str]| request(&line(words), None, no_files).map(|r| r.command);
        assert_eq!(
            choose(&[
                "choose",
                "ankh#1",
                "--cost",
                "low",
                "--option",
                "--role",
                "--question",
                "--json",
                "--option",
                "--milestone",
                "--why",
                "--reply",
                "--took",
                "--role",
            ]),
            Ok(Command::Choose {
                issue: IssueId::new("ankh", "1"),
                question: "--json".into(),
                options: vec!["--role".into(), "--milestone".into()],
                took: "--role".into(),
                why: "--reply".into(),
                cost: Some("low".into()),
            })
        );
        for (words, refused) in [
            (
                &["choose", "--json", "ankh#1"][..],
                "--json goes with status and replay only",
            ),
            (&["choose"][..], "missing ISSUE"),
            (&["choose", "ankh"][..], "ankh is not an issue"),
            (&["choose", "ankh#1", "--took"][..], "--took needs its text"),
            (
                &["choose", "ankh#1", "pigeon"][..],
                "pigeon is none of them",
            ),
            (
                &["choose", "ankh#1", "--cost", "low", "--cost", "high"][..],
                "--cost is given twice",
            ),
        ] {
            let why = choose(words).expect_err("refused");
            assert!(why.contains(refused), "{words:?}: {why}");
        }
    }

    #[test]
    fn file_reads_project_title_body_and_milestone_and_investigated_its_group() {
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let r = request(
            &line(&[
                "file",
                "ankh",
                "Wind the clock",
                "-",
                "--milestone",
                "First",
            ]),
            Some("investigator-1".into()),
            |p| {
                assert_eq!(p, Path::new("-"));
                Ok("Wind it nightly.\nDepends on #12\n".into())
            },
        )
        .expect("request");
        assert_eq!(r.by, Some(AgentId::new("investigator-1")));
        assert_eq!(
            r.command,
            Command::File {
                project: ProjectId::new("ankh"),
                title: "Wind the clock".into(),
                body: "Wind it nightly.\nDepends on #12\n".into(),
                milestone: Some("First".into()),
                depends_on: Vec::new(),
            }
        );
        let linked = request(
            &line(&[
                "file",
                "ankh",
                "Wind the clock",
                "--depends-on",
                "ankh#12",
                "Wind",
                "it",
                "--depends-on",
                "klatch#4",
            ]),
            None,
            no_files,
        )
        .expect("request");
        assert!(matches!(
            linked.command,
            Command::File { body, depends_on, .. }
                if body == "Wind it"
                    && depends_on == [IssueId::new("ankh", "12"), IssueId::new("klatch", "4")]
        ));
        assert!(
            request(
                &args("file ankh title body --depends-on twelve"),
                None,
                no_files
            )
            .is_err_and(|why| why.contains("twelve is not an issue")),
            "an issue is project#key"
        );
        let inline = request(
            &line(&["file", "ankh", "Wind the clock", "Wind", "it"]),
            None,
            no_files,
        )
        .expect("request");
        assert!(matches!(
            inline.command,
            Command::File { body, milestone: None, .. } if body == "Wind it"
        ));
        assert!(
            request(&args("file ankh title"), None, no_files).is_err(),
            "no body"
        );
        assert_eq!(
            request(&args("investigated watch"), None, no_files).map(|r| r.command),
            Ok(Command::Investigated {
                group: GroupId::new("watch")
            })
        );
    }

    #[test]
    fn the_corpus_forms_become_their_commands() {
        use temet_work_core::gate::{
            Conflict, ConflictKind, Location, PieceKey, PieceScope, ProposedText,
        };
        use temet_work_core::ids::{GateId, MachineId};
        let files = |p: &Path| match p.to_str() {
            Some("report.txt") => {
                Ok("contradiction AGENTS.md:3 rule 2:1 dusk against dawn\n".into())
            }
            Some("agents.md") => Ok("Patrol the Shades at dawn.\n".into()),
            Some("stages.json") => Ok("[\"plan\", \"review\"]".into()),
            _ => Err(format!("no file {}", p.display())),
        };
        let read = |line: &[&str]| {
            let line: Vec<String> = line.iter().map(|s| s.to_string()).collect();
            request(&line, None, files).map(|r| r.command)
        };
        assert_eq!(read(&["corpus"]), Ok(Command::Corpus { gate: None }));
        assert_eq!(
            read(&["corpus", "gate-7"]),
            Ok(Command::Corpus {
                gate: Some(GateId(7))
            })
        );
        assert_eq!(
            read(&["corpus", "report", "7", "report.txt"]),
            Ok(Command::CorpusReport {
                gate: GateId(7),
                conflicts: vec![Conflict {
                    kind: ConflictKind::Contradiction,
                    a: Location {
                        path: "AGENTS.md".into(),
                        line: 3
                    },
                    b: Location {
                        path: "rule 2".into(),
                        line: 1
                    },
                    why: "dusk against dawn".into(),
                }],
                near: Vec::new(),
            })
        );
        assert_eq!(
            read(&[
                "corpus", "resolve", "7", "1", "the", "rota", "--json", "changed"
            ]),
            Ok(Command::CorpusResolve {
                gate: GateId(7),
                conflict: 1,
                reason: "the rota --json changed".into(),
            })
        );
        assert_eq!(
            read(&[
                "corpus",
                "propose",
                "--why",
                "the watch starts at dawn",
                "--file",
                "work:ankh-morpork/watch",
                "AGENTS.md",
                "agents.md",
                "--remove",
                "config:pseudopolis:~/.claude",
                "rules/night.md",
                "--stages",
                "ankh-morpork/watch",
                "stages.json",
            ]),
            Ok(Command::Propose {
                texts: vec![
                    ProposedText {
                        piece: PieceKey {
                            scope: PieceScope::Work(ProjectId::new("ankh-morpork/watch")),
                            path: "AGENTS.md".into(),
                        },
                        text: Some("Patrol the Shades at dawn.\n".into()),
                    },
                    ProposedText {
                        piece: PieceKey {
                            scope: PieceScope::Config(
                                MachineId::new("pseudopolis"),
                                "~/.claude".into()
                            ),
                            path: "rules/night.md".into(),
                        },
                        text: None,
                    },
                    ProposedText {
                        piece: PieceKey {
                            scope: PieceScope::Stages(ProjectId::new("ankh-morpork/watch")),
                            path: "stages".into(),
                        },
                        text: Some("[\"plan\", \"review\"]".into()),
                    },
                ],
                why: "the watch starts at dawn".into(),
            })
        );
        assert_eq!(
            corpus_local(&args("corpus apply gate-7")),
            Some(Ok(CorpusLocal::Apply(GateId(7), None)))
        );
        assert_eq!(
            corpus_local(&args("corpus apply 7 --machine pseudopolis")),
            Some(Ok(CorpusLocal::Apply(
                GateId(7),
                Some("pseudopolis".into())
            )))
        );
        assert!(matches!(
            corpus_local(&args("corpus apply 7 --machine")),
            Some(Err(_))
        ));
        assert_eq!(
            corpus_local(&args("corpus near 7")),
            Some(Ok(CorpusLocal::Near(GateId(7))))
        );
        assert_eq!(corpus_local(&args("corpus 7")), None);
        for refused in [
            &["corpus", "resolve", "7", "0", "why"][..],
            &["corpus", "resolve", "7", "1"],
            &[
                "corpus",
                "propose",
                "--file",
                "work:watch",
                "AGENTS.md",
                "agents.md",
            ],
            &[
                "corpus",
                "propose",
                "--why",
                "dawn",
                "--remove",
                "attic",
                "AGENTS.md",
            ],
            &["corpus", "propose", "--why", "dawn"],
            &["corpus", "seven"],
            &["corpus", "--json"],
        ] {
            assert!(read(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn corpus_apply_reads_a_held_gate_from_the_socket_and_writes_its_text() {
        use crate::corpus_apply::tests::{AFTER, BEFORE, gate, scratch};
        use temet_work_core::gate::WriteText;
        use temet_work_core::{Host, Reply, World};
        let dir = scratch("cli-apply");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, BEFORE).expect("before");
        let record = gate(&dir, Some(AFTER), WriteText::After);
        let mut world = World::default();
        world.gates.insert(record.id, record.clone());
        let mut host = Host::new(world, Vec::new());
        let mut ask = |command: Command| -> Result<Reply, String> {
            let reply = match &command {
                Command::Text { key, .. } => Reply::Text {
                    project: record.project.clone(),
                    key: key.clone(),
                    version: 1,
                    at_ms: 1,
                    text: Some(AFTER.into()),
                },
                _ => crate::socket::answer(
                    &mut host,
                    0,
                    &Request::new(None, command),
                    &temet_work_core::Peer::Person,
                )?,
            };
            let wire = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
            serde_json::from_str(&wire).map_err(|e| e.to_string())
        };
        let done = run_corpus_local(CorpusLocal::Apply(record.id, None), &dir, &mut ask);
        assert!(done.is_ok(), "{done:?}");
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), Some(AFTER));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corpus_apply_on_a_named_machine_finds_a_text_kept_under_another_project() {
        use crate::corpus_apply::tests::{AFTER, BEFORE, gate, scratch};
        use temet_work_core::gate::{PieceScope, WriteText};
        use temet_work_core::ids::MachineId;
        let dir = scratch("cli-apply-named");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, BEFORE).expect("before");
        let mut record = gate(&dir, Some(AFTER), WriteText::After);
        record.changes[0].piece.scope =
            PieceScope::Config(MachineId::new("pseudopolis"), dir.display().to_string());
        let guild = ProjectId::new("ankh-morpork/guild");
        let assassins = ProjectId::new("ankh-morpork/assassins");
        let asked = std::cell::RefCell::new(Vec::new());
        let mut ask = |command: Command| -> Result<temet_work_core::Reply, String> {
            Ok(match command {
                Command::Corpus { .. } => temet_work_core::Reply::Gate {
                    gate: Box::new(record.clone()),
                    page: String::new(),
                    corpora: vec![(assassins.clone(), Vec::new())],
                    projects: vec![assassins.clone(), guild.clone()],
                },
                Command::Text { project, key } => {
                    asked.borrow_mut().push(project.clone());
                    temet_work_core::Reply::Text {
                        text: (project == guild).then(|| AFTER.to_string()),
                        project,
                        key,
                        version: 1,
                        at_ms: 1,
                    }
                }
                other => return Err(format!("not asked here: {other:?}")),
            })
        };
        let done = run_corpus_local(
            CorpusLocal::Apply(record.id, Some("pseudopolis".into())),
            &dir,
            &mut ask,
        );
        assert!(done.is_ok(), "{done:?}");
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), Some(AFTER));
        assert_eq!(*asked.borrow(), [record.project.clone(), assassins, guild]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_analysts_commands_and_the_step_and_text_reads_become_their_commands() {
        use temet_work_core::offering::{Change, Gate, Offer};
        let offer = r#"{"project": "ankh", "role": "author", "pattern": "authors miss the rota's edge cases",
            "change": {"kind": "agent", "model": "opus"}, "expects_fix": ["7"]}"#;
        let from_stdin = |p: &Path| {
            assert_eq!(p, Path::new("-"));
            Ok(offer.to_string())
        };
        assert_eq!(
            request(&args("offer -"), None, from_stdin).map(|r| r.command),
            Ok(Command::Offer {
                offer: Box::new(Offer {
                    project: ProjectId::new("ankh"),
                    role: Role::Author,
                    pattern: "authors miss the rota's edge cases".into(),
                    change: Change::Agent {
                        runtime: None,
                        model: Some("opus".into()),
                        effort: None,
                    },
                    expects_fix: vec!["7".into()],
                    expects_break: Vec::new(),
                }),
            })
        );
        assert!(
            request(&args("offer -"), None, |_| Ok("{}".into()))
                .is_err_and(|why| why.contains("the offer is JSON")),
        );
        assert_eq!(
            request(&args("analysed watch"), None, no_files).map(|r| r.command),
            Ok(Command::Analysed {
                group: GroupId::new("watch")
            })
        );
        assert_eq!(
            request(&args("offerings"), None, no_files).map(|r| r.command),
            Ok(Command::Offerings)
        );
        assert_eq!(
            request(
                &args("offering overturn 3 holdout the replay ran --json on the wrong clock"),
                None,
                no_files
            )
            .map(|r| r.command),
            Ok(Command::OverturnOffering {
                id: temet_work_core::ids::OfferingId(3),
                gate: Gate::Holdout,
                reason: "the replay ran --json on the wrong clock".into(),
            })
        );
        for refused in [
            "offering overturn 3 holdout",
            "offering overturn three holdout why",
            "offering overturn 3 tuesday why",
            "offering keep 3",
        ] {
            assert!(
                request(&args(refused), None, no_files).is_err(),
                "{refused}"
            );
        }
        assert_eq!(
            request(&args("steps ankh#7"), None, no_files).map(|r| r.command),
            Ok(Command::Steps {
                issue: Some(IssueId::new("ankh", "7")),
                project: None,
                open: false,
            })
        );
        assert_eq!(
            request(&args("steps --project ankh --open"), None, no_files).map(|r| r.command),
            Ok(Command::Steps {
                issue: None,
                project: Some(ProjectId::new("ankh")),
                open: true,
            })
        );
        for refused in ["steps", "steps ankh#7 --project ankh", "steps ankh"] {
            assert!(
                request(&args(refused), None, no_files).is_err(),
                "{refused}"
            );
        }
        assert_eq!(
            request(&args("text ankh step/6/1/gathered"), None, no_files).map(|r| r.command),
            Ok(Command::Text {
                project: ProjectId::new("ankh"),
                key: "step/6/1/gathered".into(),
            })
        );
        assert!(request(&args("text ankh"), None, no_files).is_err());
    }

    #[test]
    fn depend_reads_the_issue_and_each_issue_it_waits_for() {
        assert_eq!(
            request(&args("depend ankh#2 ankh#1 klatch#4"), None, no_files).map(|r| r.command),
            Ok(Command::Depend {
                issue: IssueId::new("ankh", "2"),
                on: vec![IssueId::new("ankh", "1"), IssueId::new("klatch", "4")],
            })
        );
        assert!(
            request(&args("depend ankh#2"), None, no_files)
                .is_err_and(|why| why.starts_with("missing ON, the issue ankh#2 waits for")),
            "nothing to wait for"
        );
        assert!(
            request(&args("depend ankh#2 one"), None, no_files)
                .is_err_and(|why| why.contains("one is not an issue")),
        );
    }

    #[test]
    fn closed_reads_its_group() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("closed watch"),
            Ok(Command::Closed {
                group: GroupId::new("watch")
            })
        );
        assert!(read("closed").is_err_and(|e| e.contains("missing GROUP")));
        assert!(USAGE.contains("\ntemet-work closed GROUP "));
    }

    #[test]
    fn json_asks_status_for_the_view_and_is_refused_on_any_other_command() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(read("status"), Ok(Command::Status));
        assert_eq!(read("status --json"), Ok(Command::View));
        for line in [
            "issue ankh#1 --json",
            "closed watch --json",
            "screen author-1 --json",
            "ready ankh#1 --json",
            "review ankh#1 approve --json",
            "settings radar --json",
            "unset radar model --json",
            "set radar --json model opus",
            "file --json ankh title body",
            "investigated watch --json",
            "--json status",
        ] {
            assert!(
                read(line).is_err_and(|e| e.contains("temet-work status [--json]")),
                "{line}"
            );
        }
        assert!(matches!(
            read("set radar investigate ask the Guild --json first"),
            Ok(Command::Set { value, .. }) if value == "ask the Guild --json first"
        ));
        assert!(matches!(
            read("rule ankh#1 fix print --json too"),
            Ok(Command::Rule { reason, .. }) if reason == "print --json too"
        ));
        assert!(matches!(
            read("review ankh#1 block --json"),
            Ok(Command::Review { verdict: Verdict::Block { points }, .. }) if points == ["--json"]
        ));
    }

    #[test]
    fn reads_a_plan_from_yaml() {
        let yaml = "checks:\n  - done_when: the clock strikes thirteen\n    proven_by: listening at midnight\n";
        let r = request(
            &args("plan ankh#1 plan.yaml"),
            Some("refiner-1".into()),
            |_| Ok(yaml.to_string()),
        )
        .expect("request");
        assert_eq!(r.by, Some(AgentId::new("refiner-1")));
        let Command::Plan { issue, plan } = r.command else {
            panic!("not a plan");
        };
        assert_eq!(issue, IssueId::new("ankh", "1"));
        assert_eq!(plan.checks[0].proven_by, "listening at midnight");
    }

    #[test]
    fn reads_review_points_one_argument_each() {
        let mut a = args("review ankh#1 block");
        a.push("no test for a stopped clock".into());
        a.push("the bell is too loud".into());
        let r = request(&a, None, no_files).expect("request");
        assert_eq!(
            r.command,
            Command::Review {
                issue: IssueId::new("ankh", "1"),
                verdict: Verdict::Block {
                    points: vec![
                        "no test for a stopped clock".into(),
                        "the bell is too loud".into()
                    ]
                },
                failed: Vec::new(),
                open: Vec::new(),
            }
        );
    }

    #[test]
    fn review_reads_each_failed_check_and_open_point_wherever_it_is() {
        let words = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let review = |line: &[&str]| request(&words(line), None, no_files).map(|r| r.command);
        assert_eq!(
            review(&[
                "review",
                "watch#4",
                "--open",
                "2",
                "block",
                "the clapper is loose",
                "--failed",
                "2",
                "--open",
                "1",
            ]),
            Ok(Command::Review {
                issue: IssueId::new("watch", "4"),
                verdict: Verdict::Block {
                    points: vec!["the clapper is loose".into()]
                },
                failed: vec![2],
                open: vec![2, 1],
            })
        );
        assert!(matches!(
            review(&["review", "watch#4", "approve", "--failed", "1"]),
            Ok(Command::Review { verdict: Verdict::Approve, failed, .. }) if failed == [1]
        ));
        assert!(
            review(&["review", "watch#4", "block", "x", "--failed", "two"])
                .is_err_and(|e| e.contains("--failed takes the number of a check")),
        );
        assert!(
            review(&["review", "watch#4", "block", "--open"])
                .is_err_and(|e| e.contains("--open needs the number of a point")),
        );
    }

    #[test]
    fn reads_set_unset_and_settings_with_a_role_anywhere() {
        let set = request(
            &args("set radar --role reviewer runtime codex"),
            None,
            no_files,
        )
        .expect("request");
        assert_eq!(
            set.command,
            Command::Set {
                target: Target::Id("radar".into()),
                role: Some(Role::Reviewer),
                key: "runtime".into(),
                value: "codex".into()
            }
        );
        let unset = request(&args("unset radar#44 model"), None, no_files).expect("request");
        assert_eq!(
            unset.command,
            Command::Unset {
                target: Target::Issue(IssueId::new("radar", "44")),
                role: None,
                key: "model".into()
            }
        );
        let all = request(&args("settings global --role author"), None, no_files).expect("request");
        assert_eq!(
            all.command,
            Command::Settings {
                target: Target::Global,
                role: Some(Role::Author)
            }
        );
        let words = request(
            &args("set radar investigate mind the clacks"),
            None,
            no_files,
        )
        .expect("request");
        assert!(matches!(words.command, Command::Set { value, .. } if value == "mind the clacks"));
        assert!(request(&args("set radar model"), None, no_files).is_err());
        assert!(
            request(&args("set radar --role janitor model x"), None, no_files)
                .is_err_and(|e| e.contains("no role janitor"))
        );
    }

    #[test]
    fn reads_overturn_and_proposal() {
        let r =
            request(&args("overturn 7 1 it was easier to undo"), None, no_files).expect("request");
        assert_eq!(
            r.command,
            Command::Overturn {
                decision: DecisionId(7),
                option: 1,
                reason: "it was easier to undo".into()
            }
        );
        let keep = request(&args("proposal 2 keep"), None, no_files).expect("request");
        assert_eq!(
            keep.command,
            Command::Proposal {
                rule: RuleId(2),
                keep: true
            }
        );
        let drop = request(&args("proposal 2 drop"), None, no_files).expect("request");
        assert!(matches!(
            drop.command,
            Command::Proposal { keep: false, .. }
        ));
        let trial = request(&args("proposal 3 trial"), None, no_files).expect("request");
        assert_eq!(trial.command, Command::Trial { rule: RuleId(3) });
        assert!(request(&args("proposal 2 maybe"), None, no_files).is_err());
        assert!(request(&args("overturn x 1 why"), None, no_files).is_err());
        assert!(request(&args("overturn 7"), None, no_files).is_err());
    }

    #[test]
    fn refuses_a_bad_issue_or_command_with_how_to_call_it() {
        assert!(
            request(&args("ready radar"), None, no_files).is_err_and(|e| e.contains("project#key"))
        );
        assert!(
            request(&args("launch ankh#1"), None, no_files)
                .is_err_and(|e| e.contains("temet-work status"))
        );
        assert!(request(&args("plan ankh#1 x.yaml"), None, no_files).is_err());
    }

    #[test]
    fn a_notes_id_is_a_version_7_uuid_that_sorts_by_when_it_was_made() {
        let first = fresh_id().expect("an id");
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = fresh_id().expect("an id");
        for id in [&first, &second] {
            assert!(temet_work_core::notes::is_uuid(id), "{id}");
            assert_eq!(&id[14..15], "7", "{id}");
            assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"), "{id}");
        }
        assert!(first < second, "{first} {second}");
    }
}
