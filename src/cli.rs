//! The command line's arguments, read into a request for the daemon.

use std::path::Path;

use temet_work_core::ids::{AgentId, DecisionId, GroupId, IssueId, MachineId, ProjectId, RuleId};
use temet_work_core::machine::MachineChange;
use temet_work_core::model::{Plan, Role};
use temet_work_core::settings::Target;
use temet_work_core::{At, Command, Request, Verdict};

pub use temet_work_core::launch::{AGENT_VAR, SECRET_VAR};

/// How to call `temet-work`.
pub const USAGE: &str = "\
temet-work                                  a person at a desktop: opens the app's window
temet-work status [--json]                  the state as text, or with --json as data
temet-work list PROJECT                     open milestones and issues as JSON
temet-work functions ISSUE                  planned functions and other open issues changing each
temet-work issue ISSUE [--json]             one issue in full, with its text from the last sync
temet-work note --run ID -                 finishes the scheduled session with its result from stdin
temet-work note ISSUE --kind KIND -         records a note on an open issue, its text on standard input:
                                            KIND is result, finding, tried or handoff
temet-work notes ISSUE --step N --as-read     the results as step N received them
temet-work notes ISSUE [--kind K] [--stage S]  the notes on an issue, done or open
temet-work ask ISSUE ROLE -                 ask the refiner, author or reviewer for a numbered reply
temet-work answer ISSUE N -                 reply to peer question N with text on standard input
temet-work questions ISSUE [--before N]     read up to 20 peer questions and replies, newest first
temet-work tell ISSUE ROLE -                an agent's: sends a message to the agent of ROLE (refiner,
                                            author, reviewer or arbiter) on the issue it works on, its
                                            text on standard input; it arrives once that agent's turn
                                            ends, and an ended one is resumed to read it
temet-work notes --search WORDS [--project P] [--kind K]  the notes on any issue holding WORDS
temet-work changes PROJECT [--after ID] [--kind KIND]           one page of committed repository changes
temet-work emit PROJECT KIND KEY=VALUE...                      a person records a repository change
temet-work schedule PROJECT                 the project's schedules and yours for it, with their runs
temet-work schedule PROJECT test NAME [--event KIND KEY=VALUE...]
                                            what a run would do, starting none
temet-work schedule PROJECT match KIND KEY PATTERN
                                            which of the last 40 changes of KIND a filter accepts
temet-work schedule PROJECT report NAME RUN one run's outcome and log
temet-work schedule PROJECT run NAME        a person's: asks for a run now
temet-work schedule PROJECT on|off NAME [--expect VERSION|--force]
                                            a person's: turns a schedule on or off
temet-work schedule PROJECT gallery         the schedules temet-work ships
temet-work schedule PROJECT copy NAME       a shipped schedule's table, for .temet/flow.toml
temet-work schedule PROJECT add NAME [-]    a person's: adds a shipped schedule to your own, or with -
                                            the [[schedule]] table on standard input
temet-work thread ISSUE [--after N|--json [--before N]]         the issue's recorded activity (also: timeline)
temet-work brief ISSUE --stage S [--json]  preview the stage prompt, sources and sizes without starting it
temet-work brief print ISSUE [--stage S] [--json]  what each stage of the issue's workflow tells a session, each
                                            part with its source, read from this checkout's instruction files
temet-work brief check PROJECT [--at COMMIT]  the conflicts between the stages of the project's workflow, each
                                            with the path and line of both sides; --at reads the checkout's
                                            files at COMMIT
temet-work runs ISSUE                       the issue's runs by stage, as JSON: who ran each, on which
                                            machine and model, from when to when
temet-work merged PROJECT [--label L] [--file F]   merged pulls, newest first, as JSON
temet-work scores [--by brief|agent|stage|workflow|project|lessons|corpus|piece] [--since YYYY-MM-DD]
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
                                            --runner herdr|tmux, --asked-by person|gate:ID,
                                            --chain (also every stage after STAGE)
temet-work closed GROUP                     every issue a person closed where GROUP takes issues from
temet-work closed PROJECT --milestone M [--days N]
                                            closed issues in milestone M of PROJECT over the last N 24-hour days (default 7), as JSON
temet-work called PROJECT#KEY:N             agents called by step N or its command result
temet-work points PROJECT#KEY:N             resume points for step N
temet-work resume-agent AGENT [--at POINT]  a person's: resume an ended session on its original machine
temet-work screen AGENT                     what an agent's terminal shows now
temet-work change ISSUE [PROJECT] [--by-commit|--json]
                                            each open pull request of the issue whole, from
                                            where its branch left the default branch; with
                                            --by-commit each commit with its id, message and diff
temet-work project-of MACHINE PATH
temet-work pulls PROJECT                    open pulls and those merged or closed in the last seven days, as JSON
temet-work offers PROJECT                   models, efforts and agent paths at the default head
temet-work docs PROJECT                     repository documents and machine instructions (person)
temet-work sessions PROJECT                 session history in project folders (person)
temet-work show PROJECT PATH --on MACHINE   a local instruction listed by docs (person)
temet-work show PROJECT PATH [--at ISSUE|COMMIT]
                                            a file of the repository, or a folder's entries, at
                                            the default branch's head, the issue's pull request
                                            head or a commit
temet-work search PROJECT PATTERN [--at ISSUE|COMMIT]
temet-work search PROJECT WORDS --issues
                                            each line matching PATTERN (a regular expression,
                                            as grep -E) as path:line:text, at the same points
temet-work code PROJECT NAME|FILE:LINE [--callers] [--at COMMIT]
                                            a whole Rust or JavaScript function or its callers
                                            at the default branch's head or a commit
temet-work ci ISSUE [--json]                each check of the issue's pull requests, and the
                                            output of each failing one
temet-work plan ISSUE FILE                  a refiner's plan, as YAML; FILE - reads it from standard input
temet-work plan ISSUE --stages -            one YAML document with checks and issue stages on standard input
temet-work ready ISSUE PULL|REPO=PULL...     the pull request is open and the checks hold;
                                            PULL is its number, needed the first time;
                                            the first ready after a block takes
                                            --reply TEXT once for each of its points
temet-work review ISSUE approve
temet-work review ISSUE block POINT...      what to fix, one argument each; --failed N
                                            for each check that does not hold (a block
                                            with none counts as an approve), and
                                            --open N for each point of the round before
                                            still not dealt with, each counted from 1; on
                                            an issue that changes several repositories,
                                            a point may start with REPO: to name its own
temet-work rule ISSUE RULING...           one argument per point of the last block,
                                            in its order: \"N upheld: why\" or
                                            \"N rejected: why\"; none upheld merges
temet-work rule ISSUE approve REASON
temet-work rule ISSUE fix REASON
temet-work rule ISSUE --question N -        the arbiter's: rules question N put to it, the ruling on
                                            standard input; it reaches the asker as a message
temet-work arbitrate ISSUE [--option TEXT...] -
                                            an agent's: puts a question to the arbiter of the issue it
                                            works on, the question on standard input, when it cannot go
                                            on without a decision it may not make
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
temet-work notices [--json]                 what waits on a person now: a start that failed, a
                                            stage held, a stage file that does not read, a
                                            problem; each with its id and version
temet-work notices dismiss ID [--expect VERSION | --force]
                                            a person's: hide one in every window until it clears
temet-work experiments                      the running and finished experiments, rule trials among
                                            them as rule-N, with their arms and results
temet-work refine ISSUE [--title TEXT] [--check TEXT [--proven-by TEXT]]... [--no-checks] [--send]
                                            a person's: write the issue's title to its tracker and
                                            set the checks a person holds it to, each --check
                                            followed by what proves it if you name it; --check
                                            replaces them, --no-checks removes them all, and with
                                            neither they stay; --send hands it to a refiner now
temet-work tidy [PROJECT] [--dry-run]      preview or clean finished work on each machine
temet-work read-tracker PROJECT            a person's: read the project's tracker now
temet-work hold                             a person's: hold the daemon, so no issue is taken, no
                                            investigation starts, and an issue with nothing merged
                                            gets no new agent, fix, review or merge; agents at
                                            work finish their turn
temet-work resume                           a person's: lift the hold, so work starts again
temet-work pause PROJECT                    a person's: pause one project's automatic work. Nothing
                                            starts on it by itself, agents at work finish their
                                            turn, and start ISSUE --stage STAGE still starts one
                                            stage; the other projects go on
temet-work start PROJECT                    a person's: start its automatic work again
temet-work project add SOURCE [--flag value]...
temet-work project remove ID
temet-work project set ID authors=N|main path=PATH
temet-work machine set NAME KEY VALUE [--expect VERSION | --force]
temet-work group add ID projects=A,B does=refine,author agent=ID [milestones=M,N] [name=TEXT]
temet-work group remove ID
temet-work group set ID [projects=A,B] [milestones=M,N] [does=...] [agent=ID] [name=TEXT]
temet-work agent add ID runtime=R model=M [effort=E]
temet-work agent remove ID
temet-work agent set ID [runtime=R] [model=M] [effort=E]
                                            a person's: change what the machine file lists, as an edit
                                            of it: the daemon checks the change as it checks a save,
                                            applies it and writes the file again, keeping its comments.
                                            A list is comma-separated and an empty one (milestones=)
                                            is none; an agent a group still names is refused for
                                            removal; project add is temet-work add
temet-work tracker ISSUE                    the issue's labels, milestone and version on its tracker, and
                                            the labels and open milestones it can take, as JSON
temet-work label ISSUE LABEL... [--expect VERSION]
                                            a person's, or a scheduled session's whose schedule allows
                                            labels: add labels its repository has, and keep the others
temet-work assign-milestone ISSUE NUMBER [--expect VERSION]
                                            a person's, or a scheduled session's whose schedule allows
                                            milestone: put an issue that has no milestone in an open one
temet-work order PROJECT --milestone M [--before N | --after N]
temet-work order PROJECT --issue N --milestone M [--before K | --after K]
                                            a person moves a numbered item in a saved list
                                            on the project owner, to the end without an anchor
temet-work milestone run|pause|resume|stop PROJECT MILESTONE [--until STAGE] [--at TIME]
                                            a person's: run a milestone (--until STAGE names the
                                            last stage in each flow that has it), pause it
                                            (nothing new starts, agents at work go on), lift the
                                            pause, or stop it (its issues wait for a person); --at
                                            sets it for a time, hh:mm or \"yyyy-mm-dd hh:mm\" local
temet-work milestone PROJECT MILESTONE --cancel run|pause|resume|stop
                                            a person's: take back the time set for that action
                                            milestone changes take --expect VERSION or --force
temet-work workflow ISSUE run|wait [--until STAGE|end] [--chain] [--dry-run] [--force]
                                            keep the saved stop unless --until is given
temet-work move ISSUE STAGE [--expect VERSION|--force]
                                            person only. Use an exact stage from the issue's moves.
                                            Unfinished predecessors are recorded as skipped.
                                            The words new and ready also work.
temet-work stop AGENT                       a person's: stop one agent's terminal; no agent starts
                                            on its issue until temet-work start ISSUE
temet-work warm PROJECT STAGE [--expect VERSION|--force]
                                            a person's: make the stage's warm session now
temet-work warm PROJECT --off [--expect VERSION|--force]
                                            a person's: keep no warm sessions for the project
temet-work start ISSUE --stage STAGE [--expect VERSION|--force]
                                            a person starts that stage: a session, its fix,
                                            a review, a command, or the merge
temet-work start ISSUE                      a person's: let agents start again on an issue whose
                                            agent a person stopped; that agent stays stopped
temet-work assign ISSUE AGENT               a person's: move a running refiner, reviewer or arbiter
                                            onto an issue whose stage needs that role now; the
                                            issue's agent of that role is stopped, and the issue
                                            the moved one left gets a fresh one
temet-work unassign ISSUE AGENT             a person's: take an agent off the issue it works on and
                                            stop its session now; the issue gets a fresh agent of
                                            that role once it has ended, if its stage needs one
temet-work file PROJECT TITLE BODY [--milestone M] [--depends-on ISSUE]... [--part-of ISSUE]
                                            an investigator's, or a refiner's with --part-of ISSUE:
                                            file an issue in a project or area its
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
temet-work steps ISSUE [--before N]         the issue's steps as JSON, or the last 20 below N
temet-work steps --project PROJECT [--open] every step of the project's issues, with --open only
                                            those that still run
temet-work text PROJECT KEY                 the text kept under KEY in PROJECT, as JSON
temet-work set TARGET [--role ROLE] KEY VALUE [--expect VERSION|--force]
                                            give a setting a value at one level
temet-work unset TARGET [--role ROLE] KEY [--expect VERSION|--force]
                                            remove it, so the next level answers
temet-work settings TARGET [--role ROLE] [--json]
                                            show effective settings, with defaults and sources in JSON
temet-work mcp [--allow read|act]           the same views and commands as MCP tools, for agents;
                                            read (the default) offers status, issue, closed,
                                            screen, settings, change, show, search, code and ci
temet-work parts                            the parts in this build
temet-work add [FOLDER|REPOSITORY] [--start] [--ask] [--path P] [--id ID] [--authors N|main]
           [--group G] [--does STAGES] [--agent A] [--runtime R] [--model M] [--effort E]
           [--no-group] [--create OWNER/NAME [--public]] [--print] [--config FILE]
                                            a person's: adds the project of this folder, or of
                                            the one named, from what its repository says and
                                            defaults for the rest; it begins paused unless
                                            --start; --ask asks at a terminal; --create makes
                                            a private GitHub repository for a folder that has
                                            none and pushes its files; opens a pull
                                            request adding its .temet-work/config.toml when it has
                                            none, and writes its entry in the machine file;
                                            --print writes nothing and prints both files
temet-work new REPOSITORY --path P [...]     a person's: creates the repository with its
                                            .temet-work/config.toml as the first commit, then
                                            adds it as add does
temet-work database start [--port 5432] [--name temet-work-pg]
                                            start PostgreSQL with Docker or Podman and keep any existing selection
temet-work database use URL                 select a PostgreSQL database after connecting
temet-work database status                  show the selected database, endpoint and reachability
temet-work check [--config FILE]            reads the machine file and each project's own file,
                                            starts configured extensions and prints what would run.
                                            Checks the runner, GitHub token for GitHub projects,
                                            runtime sign-ins and database. Exits 1 on failure
temet-work health [--wait SECONDS]          whether the daemon answers, waiting up to SECONDS,
                                            its readings against their budgets, its open health
                                            problems, and how often this machine's daemon started
                                            in the last 10 minutes; exits 1 when it does not
                                            answer, anything is over budget, or it started 5
                                            times since the last install
temet-work daemon-failed [--config FILE]    tells each project's notify webhook that systemd
                                            stopped the daemon; run by temet-workd-failed.service
temet-work ext install [--config FILE] [--secret NAME=REF]... PATH
                                            a person's, at a terminal: shows what the extension
                                            whose temet-ext.toml is at PATH, or in that folder,
                                            asks for, and adds it to the machine file only on a
                                            yes; a secret is env:NAME or file:PATH
temet-work ext test PROGRAM [ARG...]        runs the contract checks of the program's family,
                                            runtime, runner or tracker, through the subprocess
                                            bridge, with no daemon; prints pass, or exits 1
                                            naming the check that failed. A temet-ext.toml or
                                            its folder stands for its program, which then gets
                                            no variable of this shell but those --env NAME
                                            names, each asked for there. A tracker takes
                                            --project NAME, the project the checks read,
                                            --writable KEY, an issue they may change, and
                                            --secret REF, where its token is, before PROGRAM
temet-work token [--new]                    a person's, on the daemon's machine: make the token a
                                            client presents over TCP (listen in the machine file)
                                            and print its file's path; --new replaces one
temet-work token --tls [--new]              make the daemon's certificate and private key and print
                                            its SHA-256 fingerprint. --new replaces both files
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

/// Whether a command handled before request parsing refuses the JSON flag.
pub fn refuses_json(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        Some("help" | "-h" | "--help" | "mcp" | "parts" | "--version")
    ) && args.iter().any(|a| a == JSON)
}

/// The response to a command without a JSON form.
pub fn json_refused() -> String {
    format!(
        "{JSON} goes with status, replay, brief print, issue, ci, change, settings and timeline only\n\n{USAGE}"
    )
}

/// Whether `args` give [`JSON`] as a flag. In a command's free text (a value, a
/// title or body, a review point or a reason) it is a word like any other.
fn has_json(args: &[String]) -> bool {
    let word = |i: usize| args.get(i).map(String::as_str);
    let before_text = match word(0) {
        Some("file" | "choose" | "show" | "search" | "refine") => 2,
        Some("set" | "rule" | "overturn") => 3,
        Some("offering") => 4,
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

fn order(args: &[String]) -> Result<Command, String> {
    use temet_work_core::records::{Order, Position};
    let [project, flags @ ..] = args else {
        return Err("order needs a project".into());
    };
    if project.trim().is_empty() || project.starts_with('-') {
        return Err("order needs a named project".into());
    }
    let mut milestone = None;
    let mut issue = None;
    let mut position = Position::End;
    for pair in flags.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a number", pair[0]));
        };
        let number = value
            .parse::<u64>()
            .ok()
            .filter(|_| value.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("{flag} needs a positive number"))?;
        match flag.as_str() {
            "--milestone" if milestone.is_none() => milestone = Some(number),
            "--issue" if issue.is_none() => issue = Some(number),
            "--before" if position == Position::End => position = Position::Before(number),
            "--after" if position == Position::End => position = Position::After(number),
            _ => return Err(format!("unexpected or repeated order option {flag}")),
        }
    }
    let edit = Order {
        milestone: milestone.ok_or("order needs --milestone M")?,
        issue,
        position,
        members: Vec::new(),
    };
    edit.validate()?;
    Ok(Command::Order {
        project: ProjectId::new(project.as_str()),
        edit,
        expect: None,
    })
}

fn workflow(args: &[String]) -> Result<Command, String> {
    use temet_work_core::workflow::{Edit, Stop};
    let [issue, mode, flags @ ..] = args else {
        return Err("workflow needs ISSUE and run or wait".into());
    };
    let mut edit = Edit {
        issue: parsed_issue(issue)?,
        runs: match mode.as_str() {
            "run" => true,
            "wait" => false,
            _ => return Err("workflow needs run or wait".into()),
        },
        chain: false,
        stop: Stop::Keep,
    };
    let mut dry = false;
    let mut force = false;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--chain" if !edit.chain => edit.chain = true,
            "--dry-run" if !dry => dry = true,
            "--force" if !force => force = true,
            "--until" if edit.stop == Stop::Keep => {
                let stage = flags
                    .next()
                    .filter(|s| !s.starts_with('-') && !s.trim().is_empty())
                    .ok_or("--until needs STAGE or end")?;
                edit.stop = if stage == "end" {
                    Stop::Clear
                } else {
                    Stop::Stage(stage.clone())
                };
            }
            _ => return Err(format!("unexpected workflow argument {flag}")),
        }
    }
    Ok(if dry {
        Command::PreviewWorkflow { edit }
    } else {
        Command::ApplyWorkflow {
            edit,
            members: Vec::new(),
            force,
        }
    })
}

pub fn workflow_text(rows: &[temet_work_core::model::IssueWorkflow]) -> String {
    rows.iter()
        .map(|row| {
            let mode = if row.runs { "run" } else { "wait" };
            format!(
                "{} {mode} until {}",
                row.issue,
                row.until.as_deref().unwrap_or("end")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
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

fn peer_number(s: &str) -> Result<u32, String> {
    s.parse::<std::num::NonZeroU32>()
        .map(|n| n.get())
        .map_err(|_| format!("{s} must be a positive question number"))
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

/// How far this machine's clock is ahead of UTC now, in seconds, as `date +%z` says it.
pub(crate) fn local_offset_secs() -> Result<i32, String> {
    let out = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .map_err(|e| format!("could not read this machine's time zone: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout);
    let said = said.trim();
    let (sign, digits) = match said.split_at_checked(1) {
        Some(("+", d)) => (1, d),
        Some(("-", d)) => (-1, d),
        _ => {
            return Err(format!(
                "could not read this machine's time zone from {said:?}"
            ));
        }
    };
    match (digits.get(..2), digits.get(2..4)) {
        (Some(h), Some(m)) => match (h.parse::<i32>(), m.parse::<i32>()) {
            (Ok(h), Ok(m)) => Ok(sign * (h * 3600 + m * 60)),
            _ => Err(format!(
                "could not read this machine's time zone from {said:?}"
            )),
        },
        _ => Err(format!(
            "could not read this machine's time zone from {said:?}"
        )),
    }
}

/// Reads `project|group|agent add|remove|set ID [key=value...]`: a person's change to what
/// the machine file lists. `project add` is `temet-work add`'s, with its flags.
fn machine_command(kind: &str, args: &[String]) -> Result<Command, String> {
    let verb = args
        .get(1)
        .map(String::as_str)
        .filter(|v| matches!(*v, "add" | "remove" | "set"))
        .ok_or_else(|| format!("{kind} takes add, remove or set\n\n{USAGE}"))?;
    if kind == "project" && verb == "add" {
        let (answers, print) = crate::onboard::answers(args.get(2..).unwrap_or_default())?;
        return Ok(Command::AddProject { answers, print });
    }
    let id = args
        .get(2)
        .ok_or_else(|| format!("missing the {kind}'s ID\n\n{USAGE}"))?;
    let change = MachineChange::parse(kind, verb, id, args.get(3..).unwrap_or_default())?;
    Ok(Command::Machine { change })
}

/// Reads `milestone run|pause|resume|stop PROJECT MILESTONE [--until STAGE] [--at TIME]` and
/// `milestone PROJECT MILESTONE --cancel ACTION`; a time is read in the zone `offset` says, at
/// `now_ms` ([`temet_work_core::milestone_run::parse_at`]), asked only when there is a time.
fn milestone_command(
    args: &[String],
    now_ms: u64,
    offset: impl FnOnce() -> Result<i32, String>,
) -> Result<Command, String> {
    use temet_work_core::ids::MilestoneId;
    use temet_work_core::milestone_run::{Action, parse_at};
    let (rest, until) = take(args, "--until")?;
    let (rest, at) = take(&rest, "--at")?;
    let (rest, cancel) = take(&rest, "--cancel")?;
    let mut words = rest.iter().skip(1).map(String::as_str);
    let first = words
        .next()
        .ok_or_else(|| format!("milestone takes run, pause, resume or stop\n\n{USAGE}"))?;
    let action = if cancel.is_some() {
        None
    } else {
        Some(Action::parse(first)?)
    };
    let project = if action.is_some() {
        words.next()
    } else {
        Some(first)
    };
    let (Some(project), Some(milestone)) = (project, words.next()) else {
        return Err(format!("milestone takes PROJECT and MILESTONE\n\n{USAGE}"));
    };
    if let Some(extra) = words.next() {
        return Err(format!(
            "milestone takes PROJECT and MILESTONE, not also {extra}"
        ));
    }
    let (project, milestone) = (ProjectId::new(project), MilestoneId::new(milestone));
    if let Some(cancel) = cancel {
        if at.is_some() || until.is_some() {
            return Err("--cancel ACTION goes with PROJECT and MILESTONE alone".into());
        }
        return Ok(Command::CancelMilestoneAt {
            guard: Default::default(),
            project,
            milestone,
            action: Action::parse(&cancel)?,
        });
    }
    let at_ms = match at {
        Some(t) => Some(parse_at(&t, now_ms, offset()?)?),
        None => None,
    };
    if until.is_some() && action != Some(Action::Run) {
        return Err("--until goes with run only".into());
    }
    Ok(match action {
        Some(Action::Run) => Command::RunMilestone {
            guard: Default::default(),
            project,
            milestone,
            until,
            at_ms,
        },
        Some(Action::Pause) => Command::PauseMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
        Some(Action::Resume) => Command::ResumeMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
        _ => Command::StopMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms,
        },
    })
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

/// Reads the command line for a code-host read, or returns `None` for another command.
fn reads_code(args: &[String]) -> Option<Result<Command, String>> {
    let name = args.first()?.as_str();
    if !matches!(
        name,
        "change"
            | "ci"
            | "show"
            | "search"
            | "code"
            | "project-of"
            | "offers"
            | "pulls"
            | "docs"
            | "sessions"
    ) {
        return None;
    }
    Some(read_code(name, args))
}

fn read_code(name: &str, args: &[String]) -> Result<Command, String> {
    let json = has_json(args);
    if json && !matches!(name, "ci" | "change") {
        return Err(json_refused());
    }
    let issue = |s: Option<&String>| {
        let s = s.ok_or_else(|| format!("missing ISSUE\n\n{USAGE}"))?;
        IssueId::parse(s)
            .ok_or_else(|| format!("{s} is not an issue; write project#key, such as radar#44"))
    };
    let filtered: Vec<String> = args
        .iter()
        .filter(|a| !json || a.as_str() != "--json")
        .cloned()
        .collect();
    let rest = filtered.get(1..).unwrap_or_default();
    match name {
        "project-of" => match rest {
            [machine, path] => Ok(Command::ProjectOf {
                machine: MachineId::new(machine.as_str()),
                path: path.clone(),
            }),
            _ => Err(format!("project-of takes MACHINE PATH\n\n{USAGE}")),
        },
        "offers" | "pulls" | "docs" | "sessions" => {
            let [project] = rest else {
                return Err(format!("{name} takes one PROJECT\n\n{USAGE}"));
            };
            if project.trim().is_empty() {
                return Err(format!("{name} needs a project"));
            }
            let project = ProjectId::new(project.as_str());
            Ok(if name == "docs" {
                Command::Docs { project }
            } else if name == "sessions" {
                Command::Sessions { project }
            } else if name == "pulls" {
                Command::Pulls { project }
            } else {
                Command::Offers {
                    project,
                    hide: Vec::new(),
                }
            })
        }
        "change" => {
            let by_commit = rest.iter().any(|a| a == "--by-commit");
            if json && by_commit {
                return Err("--json and --by-commit cannot be combined".into());
            }
            let words: Vec<&String> = rest.iter().filter(|a| *a != "--by-commit").collect();
            if words.len() > 2 {
                return Err(format!(
                    "change takes ISSUE and at most one PROJECT\n\n{USAGE}"
                ));
            }
            Ok(Command::Change {
                json,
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
                json,
                issue: issue(rest.first())?,
            })
        }
        "code" => {
            for flag in ["--at", "--callers"] {
                if rest.iter().filter(|a| *a == flag).count() > 1 {
                    return Err(format!("{flag} is given twice"));
                }
            }
            let (rest, at) = take(rest, "--at")?;
            let callers = rest.iter().any(|a| a == "--callers");
            let words: Vec<_> = rest.iter().filter(|a| *a != "--callers").collect();
            let [project, query] = words.as_slice() else {
                return Err(format!("code needs PROJECT NAME|FILE:LINE\n\n{USAGE}"));
            };
            if let Some(flag) = words.iter().find(|a| a.starts_with("--")) {
                return Err(format!("unknown code option {flag}"));
            }
            Command::code(
                ProjectId::new(project.as_str()),
                query.to_string(),
                callers,
                at,
            )
        }
        "search" if rest.iter().any(|s| s == "--issues") => {
            if rest.iter().any(|s| s == "--at" || s.starts_with("--at="))
                || rest.iter().filter(|s| *s == "--issues").count() != 1
            {
                return Err("issue search takes --issues once and no --at".into());
            }
            let mut args = rest.iter().filter(|s| *s != "--issues");
            let project = args
                .next()
                .ok_or_else(|| format!("missing PROJECT\n\n{USAGE}"))?;
            let words = args.map(String::as_str).collect::<Vec<_>>().join(" ");
            if words.trim().is_empty() {
                return Err("issue search needs at least one word".into());
            }
            Ok(Command::SearchIssues {
                project: ProjectId::new(project.as_str()),
                words,
                hide: Default::default(),
            })
        }
        _ => {
            let (rest, at) = take(rest, "--at")?;
            let (rest, on) = if name == "show" {
                if rest.iter().filter(|s| *s == "--on").count() > 1 {
                    return Err("show takes --on once".into());
                }
                take(&rest, "--on")?
            } else {
                (rest, None)
            };
            let project = rest
                .first()
                .ok_or_else(|| format!("missing PROJECT\n\n{USAGE}"))?;
            let project = ProjectId::new(project.as_str());
            let text = rest.get(1..).unwrap_or_default().join(" ");
            let at = at.as_deref().map(At::parse);
            if name == "show" {
                if on.is_some() && at.is_some() {
                    return Err("show takes either --on or --at".into());
                }
                if on
                    .as_ref()
                    .is_some_and(|m| m.trim().is_empty() || text.is_empty())
                {
                    return Err("show --on needs a machine and a path".into());
                }
                Ok(Command::Show {
                    on: on.map(MachineId::new),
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

/// Reads `closed GROUP` or `closed PROJECT --milestone M [--days N]`.
fn closed_command(args: &[String]) -> Result<Command, String> {
    if let [_, group] = args
        && !matches!(group.as_str(), "--milestone" | "--role")
    {
        return Ok(Command::Closed {
            group: GroupId::new(group),
        });
    }
    let mut positional = Vec::new();
    let mut milestone: Option<String> = None;
    let mut days: Option<String> = None;
    let mut it = args.iter().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--milestone" => {
                if milestone.is_some() {
                    return Err("--milestone may be given once".into());
                }
                let value = it
                    .next()
                    .ok_or_else(|| "--milestone needs a number".to_string())?;
                milestone = Some(value.clone());
            }
            "--days" => {
                if days.is_some() {
                    return Err("--days may be given once".into());
                }
                let value = it
                    .next()
                    .ok_or_else(|| "--days needs a number".to_string())?;
                days = Some(value.clone());
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "closed takes GROUP or PROJECT --milestone M [--days N], not {other}\n\n{USAGE}"
                ));
            }
            _ => positional.push(arg.clone()),
        }
    }
    if milestone.is_none() && days.is_none() {
        return match positional.as_slice() {
            [group] => Ok(Command::Closed {
                group: GroupId::new(group),
            }),
            [] => Err(format!("missing GROUP\n\n{USAGE}")),
            [_, extra, ..] => Err(format!(
                "closed takes one GROUP, not also {extra}\n\n{USAGE}"
            )),
        };
    }
    let Some(raw_milestone) = milestone else {
        return Err(format!("--days requires --milestone M\n\n{USAGE}"));
    };
    let project = match positional.as_slice() {
        [project] => ProjectId::new(project),
        [] => return Err(format!("missing PROJECT\n\n{USAGE}")),
        [_, extra, ..] => {
            return Err(format!(
                "closed takes one PROJECT with --milestone, not also {extra}\n\n{USAGE}"
            ));
        }
    };
    let milestone = raw_milestone
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("--milestone takes a positive number, not {raw_milestone:?}"))?;
    let days = match days {
        Some(raw) => {
            let parsed = raw
                .parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("--days takes a positive number, not {raw:?}"))?;
            if parsed
                .checked_mul(temet_work_core::closed::DAY_MS)
                .is_none()
            {
                return Err(format!("--days {parsed} is too large to represent"));
            }
            parsed
        }
        None => temet_work_core::closed::DEFAULT_DAYS,
    };
    Ok(Command::ClosedMilestone {
        project,
        milestone,
        days,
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
    let by = by.filter(|b| !b.is_empty()).map(AgentId::new);
    if args.first().is_some_and(|a| a == "list") {
        return match args {
            [_, project] if !project.is_empty() && !project.starts_with('-') => Ok(Request::new(
                by,
                Command::List {
                    project: ProjectId::new(project),
                },
            )),
            _ => Err(format!("list takes PROJECT\n\n{USAGE}")),
        };
    }
    if args.first().is_some_and(|a| a == "workflow") {
        return Ok(Request::new(by, workflow(&args[1..])?));
    }
    if args.first().is_some_and(|a| a == "order") {
        return Ok(Request::new(by, order(&args[1..])?));
    }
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
    if args.first().is_some_and(|a| a == "closed") {
        if has_json(args) {
            return Err(json_refused());
        }
        return Ok(Request::new(by, closed_command(args)?));
    }
    let (args, guard, client_id) = if matches!(
        args.first().map(String::as_str),
        Some("set" | "unset" | "move" | "milestone" | "machine" | "warm")
    ) || args.starts_with(&["notices".into(), "dismiss".into()])
        || (args.first().is_some_and(|s| s == "start") && args.iter().any(|s| s == "--stage"))
        || (args.first().is_some_and(|s| s == "schedule")
            && args.get(2).is_some_and(|s| s == "on" || s == "off"))
    {
        let (mut args, expect) = take(args, "--expect")?;
        let force = args.iter().position(|arg| arg == "--force");
        if let Some(pos) = force {
            args.remove(pos);
        }
        if expect.is_some() && force.is_some() {
            return Err("--expect and --force cannot be used together".into());
        }
        let (args, client_id) = take(&args, "--id")?;
        let guard = temet_work_core::version::Guard {
            expect: expect
                .as_deref()
                .map(temet_work_core::version::Version::parse),
            force: force.is_some(),
        };
        (args, Some(guard), client_id)
    } else {
        (args.to_vec(), None, None)
    };
    let (args, role) = take_role(&args)?;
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
    if name == "start" && (role.is_some() || milestone.is_some()) {
        return Err("start takes ISSUE and an optional --stage STAGE".into());
    }
    let json = has_json(args);
    if json
        && !matches!(
            name,
            "status" | "issue" | "timeline" | "thread" | "settings" | "notices"
        )
    {
        return Err(json_refused());
    }
    let mut command = match name {
        "status" if json => Command::View,
        "status" => Command::Status,
        "functions" => Command::Functions { issue: issue()? },
        "issue" => Command::Issue {
            json,
            issue: issue()?,
        },
        "note" if args.iter().any(|s| s == "--run") => {
            let (rest, run) = take(args, "--run")?;
            let usage = "use note --run ID - or note --run ID FILE";
            let run = run.filter(|s| !s.trim().is_empty()).ok_or(usage)?;
            if rest.len() != 2 || rest[1].starts_with("--") {
                return Err(usage.into());
            }
            Command::RunNote {
                run,
                text: read(Path::new(&rest[1]))?,
            }
        }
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
        "ask" | "answer" => {
            if args.len() != 4 {
                return Err(format!(
                    "expected {name} ISSUE {} -",
                    if name == "ask" { "ROLE" } else { "N" }
                ));
            }
            let issue = issue()?;
            if name == "ask" {
                Command::Ask {
                    issue,
                    role: args[2].clone(),
                    text: read(Path::new(&args[3]))?,
                }
            } else {
                Command::Answer {
                    issue,
                    question: peer_number(&args[2])?,
                    text: read(Path::new(&args[3]))?,
                }
            }
        }
        "questions" => {
            let (rest, before) = take(args, "--before")?;
            if rest.len() != 2 {
                return Err("expected questions ISSUE [--before N]".into());
            }
            Command::Questions {
                issue: parsed_issue(&rest[1])?,
                before: before.as_deref().map(peer_number).transpose()?,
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
        "notes" if args.iter().any(|s| s == "--step" || s == "--as-read") => {
            let usage = "use notes ISSUE --step N --as-read without other flags";
            let (rest, step) = take(args, "--step")?;
            let step = step
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&n| n > 0)
                .ok_or(usage)?;
            if args.len() != 5
                || rest.len() != 3
                || rest.iter().filter(|s| *s == "--as-read").count() != 1
            {
                return Err(usage.into());
            }
            let issue = rest[1..]
                .iter()
                .find_map(|s| IssueId::parse(s))
                .ok_or(usage)?;
            Command::NotesAsRead { issue, step }
        }
        "notes" => {
            let (rest, kind) = take(args, "--kind")?;
            let (rest, stage) = take(&rest, "--stage")?;
            let (rest, search) = take(&rest, "--search")?;
            let (rest, project) = take(&rest, "--project")?;
            let (rest, after) = take(&rest, "--after")?;
            if rest.len() > 2 {
                return Err("unexpected notes argument".into());
            }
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
        "changes" => {
            let (rest, after) = take(args, "--after")?;
            let (rest, kind) = take(&rest, "--kind")?;
            let [_, project] = rest.as_slice() else {
                return Err("changes needs PROJECT [--after ID] [--kind KIND]".into());
            };
            let kind = kind
                .as_deref()
                .map(temet_work_core::repository_change::Kind::parse)
                .transpose()?;
            Command::Changes {
                project: ProjectId::new(project),
                after,
                kind,
            }
        }
        "schedule" => {
            use temet_work_core::schedule::{USAGE, Verb};
            let [_, project, verb @ ..] = args else {
                return Err(USAGE.into());
            };
            if project.is_empty() || project.starts_with('-') {
                return Err(USAGE.into());
            }
            Command::Schedule {
                project: ProjectId::new(project),
                verb: Verb::parse(verb, || read(Path::new("-")))?,
            }
        }
        "emit" => {
            let [_, project, kind, fields @ ..] = args else {
                return Err("emit needs PROJECT KIND KEY=VALUE...".into());
            };
            Command::Emit {
                project: ProjectId::new(project),
                detail: temet_work_core::repository_change::Detail::parse(kind, fields)?,
            }
        }
        "thread" | "timeline" | "decisions" => {
            let (rest, after) = take(args, "--after")?;
            let (rest, before) = take(&rest, "--before")?;
            if before.is_some() && !json {
                return Err("--before needs --json".into());
            }
            if json && after.is_some() {
                return Err("--json uses --before, not --after".into());
            }
            let s = rest.get(1).map(String::as_str).ok_or("missing ISSUE")?;
            let issue = IssueId::parse(s).ok_or_else(|| {
                format!("{s} is not an issue; write project#key, such as radar#44")
            })?;
            if name != "decisions" {
                Command::Timeline {
                    issue,
                    after,
                    before,
                    json,
                }
            } else {
                Command::Decisions { issue, after }
            }
        }
        "runs" => {
            let s = args.get(1).map(String::as_str).ok_or("missing ISSUE")?;
            let issue = IssueId::parse(s).ok_or_else(|| {
                format!("{s} is not an issue; write project#key, such as radar#44")
            })?;
            Command::Runs { issue }
        }
        "merged" => {
            let (rest, label) = take(args, "--label")?;
            let (rest, file) = take(&rest, "--file")?;
            if rest.len() != 2 || rest[1].starts_with('-') {
                return Err("usage: merged PROJECT [--label L] [--file F]".into());
            }
            Command::Merged {
                project: ProjectId::new(rest[1].as_str()),
                label,
                file,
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
        "notices" => match (args.get(1).map(String::as_str), args.len()) {
            (None, _) | (Some("--json"), 2) => Command::Notices { json },
            (Some("dismiss"), 3) if !json => Command::DismissNotice {
                id: arg(2, "ID")?.into(),
                guard: Default::default(),
            },
            _ => {
                return Err(format!(
                    "notices takes nothing, --json or dismiss ID\n\n{USAGE}"
                ));
            }
        },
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
        "screen" => Command::Screen {
            agent: AgentId::new(arg(1, "AGENT")?),
        },
        "plan" if args.get(2).is_some_and(|flag| flag == "--stages") => {
            if args.len() != 4 || args[3] != "-" {
                return Err(
                    "use plan ISSUE --stages - with one YAML document on standard input".into(),
                );
            }
            #[derive(serde::Deserialize)]
            struct WithStages {
                stages: Vec<serde_json::Value>,
                #[serde(flatten)]
                plan: Plan,
            }
            let issue = issue()?;
            let yaml = read(Path::new("-"))?;
            let WithStages { stages, plan } = serde_saphyr::from_str(&yaml)
                .map_err(|e| format!("the plan with stages is not readable: {e}"))?;
            temet_work_core::workflow::check_stage_input(&stages)?;
            Command::PlanStages {
                issue,
                plan,
                stages,
                expect: None,
            }
        }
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
            guard: Default::default(),
            issue: issue()?,
            stage: arg(2, "STAGE")?.into(),
        },
        "tidy" => {
            let mut project = None;
            let mut dry_run = false;
            for value in &args[1..] {
                match value.as_str() {
                    "--dry-run" if !dry_run => dry_run = true,
                    p if !p.starts_with('-') && !p.trim().is_empty() && project.is_none() => {
                        project = Some(ProjectId::new(p))
                    }
                    _ => return Err("usage: temet-work tidy [PROJECT] [--dry-run]".into()),
                }
            }
            Command::Tidy { project, dry_run }
        }
        "read-tracker" => Command::ReadTracker {
            project: ProjectId::new(arg(1, "PROJECT")?),
        },
        "hold" => Command::Hold,
        "pause" => Command::PauseProject {
            project: ProjectId::new(arg(1, "PROJECT")?),
        },
        "resume" => Command::Resume,
        "project" | "group" | "agent" | "machine" => machine_command(name, args)?,
        "milestone" => milestone_command(args, crate::now_ms(), local_offset_secs)?,
        "warm" => match &args[1..] {
            [project, off] if off == "--off" => Command::Set {
                guard: Default::default(),
                target: Target::Id(project.clone()),
                role: None,
                key: temet_work_core::warm::WARM.into(),
                value: "false".into(),
            },
            [project, stage] if !stage.starts_with('-') && !stage.trim().is_empty() => {
                Command::Warm {
                    project: ProjectId::new(project.as_str()),
                    stage: stage.clone(),
                    guard: Default::default(),
                }
            }
            _ => {
                return Err(format!(
                    "warm takes PROJECT STAGE or PROJECT --off\n\n{USAGE}"
                ));
            }
        },
        "start"
            if args.len() == 4
                && args[2] == "--stage"
                && !args[3].starts_with('-')
                && !args[3].trim().is_empty() =>
        {
            Command::StartStage {
                issue: issue()?,
                stage: args[3].clone(),
                guard: Default::default(),
            }
        }
        "stop" | "start" if args.len() != 2 => {
            let what = if name != "start" { "AGENT" } else { "ISSUE" };
            return Err(format!("{name} takes exactly one {what}\n\n{USAGE}"));
        }
        "called" | "points" => {
            if args.len() != 2 {
                return Err(format!("{name} takes PROJECT#KEY:N"));
            }
            let step = arg(1, "STEP")?.parse()?;
            if name == "called" {
                Command::Called { step }
            } else {
                Command::Points { step }
            }
        }
        "resume-agent" => {
            let at = match &args[1..] {
                [_] => None,
                [_, flag, point] if flag == "--at" && !point.is_empty() => Some(point.clone()),
                _ => return Err("resume-agent takes AGENT [--at POINT]".into()),
            };
            Command::ResumeAgent {
                agent: AgentId::new(arg(1, "AGENT")?),
                at,
            }
        }
        "stop" => Command::Stop {
            agent: AgentId::new(arg(1, "AGENT")?),
        },
        "start" if args.get(1).is_some_and(|id| !id.contains('#')) => Command::StartProject {
            project: ProjectId::new(arg(1, "PROJECT")?),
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
        "rule" if args.iter().any(|a| a == "--question") => {
            let (rest, question) = take(args, "--question")?;
            let n = question.unwrap_or_default();
            let from = rest
                .get(2)
                .map(String::as_str)
                .ok_or("missing the ruling: give - and send it on standard input, or a FILE")?;
            Command::Rule {
                issue: issue()?,
                approve: false,
                reason: read(Path::new(from))?,
                question: Some(n.parse().map_err(|_| {
                    format!("--question takes the number of an open question, and {n} is not one")
                })?),
            }
        }
        "rule" => match arg(2, "approve, fix or a point's ruling")? {
            word @ ("approve" | "fix") => Command::Rule {
                issue: issue()?,
                approve: word == "approve",
                reason: args.get(3..).unwrap_or_default().join(" "),
                question: None,
            },
            _ => Command::Rule {
                issue: issue()?,
                approve: false,
                reason: args.get(2..).unwrap_or_default().join("\n"),
                question: None,
            },
        },
        "arbitrate" => {
            let mut options = Vec::new();
            let mut rest = vec![args[0].clone()];
            let mut it = args.iter().skip(1);
            while let Some(a) = it.next() {
                if a == "--option" {
                    options.push(it.next().ok_or("--option needs its text")?.clone());
                } else {
                    rest.push(a.clone());
                }
            }
            let from = rest
                .get(2)
                .map(String::as_str)
                .ok_or("missing the question: give - and send it on standard input, or a FILE")?;
            Command::Arbitrate {
                issue: issue()?,
                text: read(Path::new(from))?,
                options,
            }
        }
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
            guard: Default::default(),
            target: Target::parse(arg(1, "TARGET")?),
            role,
            key: arg(2, "KEY")?.to_string(),
            value: {
                arg(3, "VALUE")?;
                args[3..].join(" ")
            },
        },
        "unset" => Command::Unset {
            guard: Default::default(),
            target: Target::parse(arg(1, "TARGET")?),
            role,
            key: arg(2, "KEY")?.to_string(),
        },
        "settings" => {
            let target = args
                .iter()
                .skip(1)
                .find(|s| s.as_str() != JSON)
                .ok_or_else(|| format!("missing TARGET\n\n{USAGE}"))?;
            Command::Settings {
                target: Target::parse(target),
                role,
                json,
            }
        }
        "file" => {
            let (rest, depends_on) = take_issues(args, "--depends-on")?;
            let (rest, parents) = take_issues(&rest, "--part-of")?;
            if parents.len() > 1 {
                return Err("file takes one --part-of issue".into());
            }
            let part_of = parents.into_iter().next();
            let arg = |i: usize, what: &str| {
                rest.get(i)
                    .map(String::as_str)
                    .ok_or_else(|| format!("missing {what}\n\n{USAGE}"))
            };
            Command::File {
                labels: Vec::new(),
                project: ProjectId::new(arg(1, "PROJECT")?),
                title: arg(2, "TITLE")?.to_string(),
                body: match arg(3, "BODY")? {
                    "-" => read(Path::new("-"))?,
                    _ => rest[3..].join(" "),
                },
                milestone,
                depends_on,
                part_of,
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
            let (rest, before) = take(&rest, "--before")?;
            let before = before
                .map(|n| {
                    n.parse::<u32>()
                        .map_err(|_| format!("--before needs a step number, got {n}"))
                })
                .transpose()?;
            if project.is_some() && before.is_some() {
                return Err("--before needs one issue".into());
            }
            let open = rest.iter().any(|a| a == "--open");
            let rest: Vec<&String> = rest.iter().filter(|a| *a != "--open").collect();
            let issue = rest.get(1).map(|s| parsed_issue(s)).transpose()?;
            if let Some(extra) = rest.get(2) {
                return Err(format!("steps takes one ISSUE, not also {extra}"));
            }
            match (issue, project) {
                (Some(issue), None) => Command::Steps {
                    before,
                    issue: Some(issue),
                    project: None,
                    open,
                },
                (None, Some(p)) => Command::Steps {
                    before: None,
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
    if let Some(guard) = guard {
        command.set_guard(guard)?;
    }
    Ok(Request {
        client_id,
        ..Request::new(by, command)
    })
}

/// A new note's id: a version 7 UUID, the milliseconds since 1970 in its first
/// six bytes and the system's random source in the rest, so ids sort by when
/// they were made.
pub(crate) fn fresh_id() -> Result<String, String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("making a client id: {e}"))?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("making a client id: {e}"))?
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
    fn every_command_line_is_read_into_the_request_it_sends() {
        cases![
            workflow_arguments,
            peer_question_commands,
            the_reads_and_a_bad_command_line_are_parsed_as_they_are_sent,
            each_command_reads_its_arguments_into_its_request,
            step_session_commands,
        ];
    }

    fn workflow_arguments() {
        use temet_work_core::workflow::Stop;
        let parse = |line| request(&args(line), None, |_| panic!("file read")).map(|r| r.command);
        assert!(
            matches!(parse("workflow watch#12 run --until plan-review --chain --dry-run"),
            Ok(Command::PreviewWorkflow {edit}) if edit.runs && edit.chain && edit.issue == IssueId::new("watch","12") && edit.stop == Stop::Stage("plan-review".into()))
        );
        assert!(
            matches!(parse("workflow watch#12 wait --until end --force"),
            Ok(Command::ApplyWorkflow { edit, force: true, .. }) if !edit.runs && !edit.chain && edit.stop == Stop::Clear)
        );
        assert!(matches!(parse("workflow watch#12 run"),
            Ok(Command::ApplyWorkflow { edit, force: false, .. }) if edit.stop == Stop::Keep));
        for line in [
            "workflow",
            "workflow watch#12",
            "workflow watch wait",
            "workflow watch#12 start",
            "workflow watch#12 run --until",
            "workflow watch#12 run --until --chain",
            "workflow watch#12 run --chain --chain",
            "workflow watch#12 run --until plan --until end",
            "workflow watch#12 run --expect 1",
            "workflow watch#12 run --role refiner",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    fn peer_question_commands() {
        let parse = |line| {
            request(&args(line), Some("author-1".into()), |path| {
                assert_eq!(path, Path::new("-"));
                Ok("Which gate?\n".into())
            })
            .map(|r| r.command)
        };
        assert_eq!(
            parse("ask watch#12 refiner -").unwrap(),
            Command::Ask {
                issue: IssueId::new("watch", "12"),
                role: "refiner".into(),
                text: "Which gate?\n".into()
            }
        );
        assert!(
            matches!(parse("answer watch#12 2 -"), Ok(Command::Answer {question:2, text,..}) if text == "Which gate?\n")
        );
        assert!(matches!(
            parse("questions watch#12 --before 42"),
            Ok(Command::Questions {
                before: Some(42),
                ..
            })
        ));
        assert!(matches!(
            parse("questions watch#12"),
            Ok(Command::Questions { before: None, .. })
        ));
        for line in [
            "answer watch#12 0 -",
            "answer watch#12 -1 -",
            "questions watch#12 --before 0",
            "questions watch#12 --before later",
            "questions watch#12 --before 4294967296",
            "ask watch#12 author",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    fn schedule_lines_are_read_as_they_are_sent() {
        use temet_work_core::repository_change::{Detail, Kind};
        use temet_work_core::schedule::Verb;
        use temet_work_core::version::{Guard, Version};
        let block = "[[schedule]]\nname='bells'\nevery='hour'\nrun='ring'";
        let parse = |s: &str| {
            request(&args(s), None, |path| {
                assert_eq!(path, Path::new("-"));
                Ok(block.into())
            })
        };
        let name = || "bells".to_owned();
        let switch = |on, guard| Verb::Switch {
            name: name(),
            on,
            guard,
        };
        let expect = Guard {
            expect: Some(Version::Token("v1-ab".into())),
            force: false,
        };
        for (line, verb) in [
            ("schedule watch", Verb::List),
            (
                "schedule watch test bells --event low_disk machine=ankh free_bytes=1 disk_free_min=2",
                Verb::Test {
                    name: name(),
                    event: Some(Detail::LowDisk {
                        machine: MachineId::new("ankh"),
                        free_bytes: 1,
                        disk_free_min: 2,
                    }),
                },
            ),
            (
                r#"schedule watch match merged branch ["release/*","!release/old"]"#,
                Verb::Match {
                    kind: Kind::Merged,
                    key: "branch".into(),
                    patterns: vec!["release/*".into(), "!release/old".into()],
                },
            ),
            (
                "schedule watch match opened number [1-3]?",
                Verb::Match {
                    kind: Kind::Opened,
                    key: "number".into(),
                    patterns: vec!["[1-3]?".into()],
                },
            ),
            ("schedule watch run bells", Verb::Run { name: name() }),
            (
                "schedule watch report bells 4",
                Verb::Report {
                    name: name(),
                    run: 4,
                },
            ),
            (
                "schedule watch on bells --expect v1-ab",
                switch(true, expect),
            ),
            (
                "schedule watch off bells --force",
                switch(false, Guard::FORCE),
            ),
            ("schedule watch gallery", Verb::Gallery),
            (
                "schedule watch add triage",
                Verb::Add {
                    name: "triage".into(),
                    block: None,
                },
            ),
            (
                "schedule watch add bells -",
                Verb::Add {
                    name: name(),
                    block: Some(block.into()),
                },
            ),
            (
                "schedule watch copy triage",
                Verb::Copy {
                    name: "triage".into(),
                },
            ),
        ] {
            let sent = parse(line).unwrap_or_else(|why| panic!("{line}: {why}"));
            let wanted = Command::Schedule {
                project: ProjectId::new("watch"),
                verb,
            };
            assert_eq!(sent.command, wanted, "{line}");
            let json = serde_json::to_string(&sent).unwrap();
            let back: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(back.command, wanted, "{json}");
        }
        for bad in [
            "schedule",
            "schedule --force",
            "schedule watch ring bells",
            "schedule watch test",
            "schedule watch test bells --event",
            "schedule watch test bells --event opened number",
            "schedule watch test bells --event opened number=1 number=2",
            "schedule watch test bells --event rung number=1",
            "schedule watch match rung number 1",
            "schedule watch match opened number",
            "schedule watch report bells",
            "schedule watch report bells 0",
            "schedule watch report bells last",
            "schedule watch run",
            "schedule watch run bells --force",
            "schedule watch on --force",
            "schedule watch off bells --force --expect v1-ab",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    fn the_reads_and_a_bad_command_line_are_parsed_as_they_are_sent() {
        use temet_work_core::repository_change::{Detail, Kind};
        schedule_lines_are_read_as_they_are_sent();
        let parse = |s: &str| request(&args(s), None, no_files).map(|r| r.command);
        assert!(
            matches!(parse("emit watch opened number=12"), Ok(Command::Emit{detail:Detail::Opened(t),..}) if t.number == "12")
        );
        assert!(
            matches!(parse("changes watch --after d-1 --kind labelled"), Ok(Command::Changes{after:Some(id),kind:Some(Kind::Labelled),..}) if id == "d-1")
        );
        let pulls = request(&args("pulls watch"), None, no_files).unwrap();
        let line = serde_json::to_string(&pulls).unwrap();
        assert_eq!(
            line,
            r#"{"by":null,"command":{"command":"pulls","project":"watch"}}"#
        );
        assert_eq!(
            serde_json::from_str::<Request>(&line).unwrap().command,
            pulls.command
        );
        assert!(USAGE.contains("pulls PROJECT"));
        for bad in [
            "pulls",
            "pulls ",
            "pulls watch guild",
            "emit watch opened",
            "emit watch opened number=1 number=2",
            "emit watch opened number=1 body=unwanted",
            "changes watch --kind bad",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for name in ["issue", "ci", "change", "timeline", "thread"] {
            let request = request(
                &args(&format!("{name} ankh-morpork/watch#12 --json")),
                None,
                no_files,
            )
            .unwrap();
            let value = serde_json::to_value(request.command).unwrap();
            assert_eq!(value["json"], true, "{name}");
            assert_eq!(value["issue"]["project"], "ankh-morpork/watch", "{name}");
        }
        let command = request(
            &args("timeline ankh-morpork/watch#12 --json --before 49"),
            None,
            no_files,
        )
        .unwrap()
        .command;
        assert!(
            matches!(command, Command::Timeline { before: Some(ref cursor), json: true, .. } if cursor == "49")
        );

        cases![
            file_sends_the_body_unchanged,
            thread_reuses_the_paginated_timeline_command_and_cache_key,
            experiment_start_reads_its_variant_and_experiments_reads_nothing,
            scores_reads_its_grouping_and_start_day,
            issue_search_accepts_words_and_refuses_a_code_revision,
            the_analysts_commands_and_the_step_and_text_reads_become_their_commands,
            json_asks_for_data_and_is_refused_on_commands_without_a_data_form,
            refuses_a_bad_issue_or_command_with_how_to_call_it,
            a_notes_id_is_a_version_7_uuid_that_sorts_by_when_it_was_made,
        ];
    }

    fn each_command_reads_its_arguments_into_its_request() {
        cases![
            code_host_reads_accept_their_selectors_and_options,
            move_passes_the_stage_name_to_the_daemon,
            refine_reads_its_title_checks_proofs_and_send_in_one_command,
            hold_and_resume_are_read_with_no_arguments,
            the_machine_commands_are_read_into_a_change_and_bad_words_are_refused,
            a_milestone_command_reads_its_project_milestone_stage_and_time,
            order_needs_exactly_one_numbered_move_and_at_most_one_anchor,
            order_reads_the_list_and_one_tracker_snapshot_then_sends_the_intent_once,
            stop_and_start_each_take_exactly_one_argument_and_are_in_the_usage,
            assign_and_unassign_read_an_issue_and_an_agent,
            ready_reads_a_bare_number_or_repo_number_pairs,
            ready_takes_a_reply_after_each_reply_flag_and_json_in_one_is_a_word,
            choose_reads_each_option_and_a_missing_cost_as_none,
            a_chooses_texts_are_whatever_follows_each_flag,
            file_reads_project_title_body_and_milestone_and_investigated_its_group,
            depend_reads_the_issue_and_each_issue_it_waits_for,
            closed_reads_its_group,
            reads_a_plan_from_yaml,
            reads_review_points_one_argument_each,
            review_reads_each_failed_check_and_open_point_wherever_it_is,
            reads_set_unset_and_settings_with_a_role_anywhere,
            reads_overturn_and_proposal,
        ];
    }

    fn file_sends_the_body_unchanged() {
        let line = args("file ankh-morpork/watch Wind-WATCH-12 -");
        assert!(
            matches!(request(&line,None,|_|Ok("Wind it".into())).map(|r|r.command),
            Ok(Command::File{body,..}) if body=="Wind it")
        );
    }

    fn no_files(_: &Path) -> Result<String, String> {
        Err("no files in this test".into())
    }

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

    fn issue_search_accepts_words_and_refuses_a_code_revision() {
        let read = |line: &[&str]| {
            request(
                &line.iter().copied().map(str::to_owned).collect::<Vec<_>>(),
                None,
                no_files,
            )
            .map(|r| r.command)
        };
        for line in [
            &["search", "watch", "red", "lamp", "--issues"][..],
            &["search", "watch", "red lamp", "--issues"][..],
        ] {
            assert_eq!(
                read(line),
                Ok(Command::SearchIssues {
                    project: ProjectId::new("watch"),
                    words: "red lamp".into(),
                    hide: Default::default()
                })
            );
        }
        for line in [
            &["search", "watch", "--issues"][..],
            &["search", "watch", " \t ", "--issues"][..],
            &["search", "watch", "lamp", "--issues", "--at", "1234567"][..],
            &["search", "watch", "lamp", "--at=1234567", "--issues"][..],
            &["search", "watch", "lamp", "--issues", "--issues"][..],
        ] {
            assert!(read(line).is_err(), "{line:?}");
        }
        assert!(
            matches!(read(&["search","watch","lamp"]),Ok(Command::Search{pattern,at:None,..}) if pattern=="lamp")
        );
        assert!(matches!(
            read(&["search", "watch", "lamp", "--at", "1234567"]),
            Ok(Command::Search { at: Some(_), .. })
        ));
    }

    fn code_host_reads_accept_their_selectors_and_options() {
        let line = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
        let read = |words: &[&str]| request(&line(words), None, no_files).map(|r| r.command);
        assert_eq!(
            read(&["change", "watch#12"]),
            Ok(Command::Change {
                json: false,
                issue: IssueId::new("watch", "12"),
                project: None,
                by_commit: false,
                hide: Vec::new(),
            })
        );
        assert_eq!(
            read(&["change", "city#12", "--by-commit", "guild"]),
            Ok(Command::Change {
                json: false,
                issue: IssueId::new("city", "12"),
                project: Some(ProjectId::new("guild")),
                by_commit: true,
                hide: Vec::new(),
            })
        );
        assert_eq!(
            read(&["ci", "watch#12"]),
            Ok(Command::Ci {
                json: false,
                issue: IssueId::new("watch", "12")
            })
        );
        assert_eq!(
            read(&["show", "watch", "src/rota.rs"]),
            Ok(Command::Show {
                on: None,
                project: ProjectId::new("watch"),
                path: "src/rota.rs".into(),
                at: None,
            })
        );
        assert_eq!(
            read(&["show", "watch", "src/", "--at", "watch#12"]),
            Ok(Command::Show {
                on: None,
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
        for (extra, query, callers, at) in [
            (&[][..], "Watch::report", false, None),
            (
                &["--callers", "--at", "deaf"][..],
                "src/watch.rs:4",
                true,
                Some("deaf"),
            ),
        ] {
            let mut args = vec!["code", "watch", query];
            args.extend_from_slice(extra);
            assert_eq!(
                read(&args),
                Ok(Command::Code {
                    project: ProjectId::new("watch"),
                    query: query.into(),
                    callers,
                    at: at.map(String::from),
                    hide: Vec::new()
                })
            );
        }
        for (words, refused) in [
            (&["code", "watch"][..], "PROJECT"),
            (&["code", "watch", "src/rota.rs:0"][..], "positive"),
            (
                &["code", "watch", "ring", "--at", "watch#12"][..],
                "hexadecimal",
            ),
            (&["code", "watch", "ring", "--at"][..], "--at needs a value"),
            (
                &["code", "watch", "--unavailable"][..],
                "unknown code option",
            ),
            (
                &["code", "watch", "ring", "--callers", "--callers"][..],
                "given twice",
            ),
            (&["change"][..], "missing ISSUE"),
            (&["change", "watch"][..], "watch is not an issue"),
            (&["change", "watch#12", "a", "b"][..], "at most one PROJECT"),
            (
                &["change", "watch#12", "--json", "--by-commit"][..],
                "--json and --by-commit cannot be combined",
            ),
            (&["ci", "watch#12", "watch#13"][..], "ci takes one ISSUE"),
            (&["show"][..], "missing PROJECT"),
            (&["search", "watch"][..], "missing PATTERN"),
            (
                &["search", "--json", "watch", "x"][..],
                "--json goes with status, replay, brief print, issue, ci, change, settings and timeline only",
            ),
            (&["show", "watch", "x", "--at"][..], "--at needs a value"),
        ] {
            let why = read(words).expect_err("refused");
            assert!(why.contains(refused), "{words:?}: {why}");
        }
    }

    fn move_passes_the_stage_name_to_the_daemon() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        for stage in ["ready", "in_review", "implement", "build"] {
            assert_eq!(
                read(&format!("move radar#1 {stage}")),
                Ok(Command::Move {
                    guard: Default::default(),
                    issue: IssueId::new("radar", "1"),
                    stage: stage.into(),
                }),
                "{stage}"
            );
        }
        assert_eq!(
            read("move radar#1 flow:ready --expect 4"),
            Ok(Command::Move {
                guard: temet_work_core::version::Guard {
                    expect: Some(temet_work_core::version::Version::Revision(4)),
                    force: false
                },
                issue: IssueId::new("radar", "1"),
                stage: "flow:ready".into()
            })
        );
        assert!(read("move radar#1").is_err_and(|e| e.starts_with("missing STAGE")));
        assert!(read("move radar ready").is_err_and(|e| e.contains("not an issue")));
        assert!(
            read("move radar#1 new --json").is_err(),
            "--json goes with status, replay, brief print, issue, ci, change, settings and timeline only"
        );
        assert!(USAGE.contains("temet-work move ISSUE STAGE"));
    }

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
                "--json goes with status, replay, brief print, issue, ci, change, settings and timeline only",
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

    fn order_reads_the_list_and_one_tracker_snapshot_then_sends_the_intent_once() {
        use crate::socket::send_prepared;
        use serde_json::json;
        use temet_work_core::version::{Refusal, Target as VersionTarget, Version};
        use temet_work_core::{Command, Reply, Request};
        let snapshot = json!({
            "repo":"city/tracker",
            "milestones":[{"number":2,"title":"Hogswatch"},{"number":5,"title":"2"}],
            "issues":[{"number":9,"milestone":2},{"number":8,"milestone":5},
                      {"number":4,"milestone":null},{"number":12,"milestone":2}],
            "closed":[{"number":16,"milestone":2}]
        });
        let parse = |line: &str| {
            let args = line
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let mut req = request(&args, None, |_| unreachable!()).unwrap();
            req.person = Some("vimes".into());
            req.secret = Some("badge".into());
            req.relayed = true;
            req
        };
        let issue = parse("order watch --issue 12 --milestone 2 --before 9");
        let milestones = parse("order watch --milestone 2 --after 5");
        let read_version = || Reply::Version {
            version: Version::Order {
                revision: 3,
                repo: "fake:city/tracker".into(),
            },
        };
        for (intent, list, members) in [
            (&issue, Some(2), vec![9, 12, 16]),
            (&milestones, None, vec![2, 5]),
        ] {
            let mut sent: Vec<Request> = Vec::new();
            let stale = Reply::version_refused(Refusal {
                why: "changed".into(),
                current: Some(Version::Revision(4)),
            });
            let reply = send_prepared(intent, |r| {
                assert_eq!(
                    (&r.person, &r.secret, r.relayed, &r.by),
                    (&intent.person, &intent.secret, true, &intent.by)
                );
                sent.push(r.clone());
                Ok(match &r.command {
                    Command::Version {
                        target: VersionTarget::Order { project, milestone },
                    } => {
                        assert_eq!(project.0, "watch");
                        assert_eq!(*milestone, list);
                        assert!(r.client_id.is_none());
                        read_version()
                    }
                    Command::Repo { repo } => {
                        assert_eq!(repo, "fake:city/tracker");
                        assert!(r.client_id.is_none());
                        Reply::Repo {
                            state: snapshot.clone(),
                        }
                    }
                    Command::Order { edit, expect, .. } => {
                        assert!(r.client_id.is_some());
                        assert_eq!(*expect, Some(3));
                        assert_eq!(edit.members, members);
                        stale.clone()
                    }
                    c => panic!("{c:?}"),
                })
            })
            .unwrap();
            assert_eq!(reply, stale);
            assert_eq!(
                sent.iter().map(|r| r.command.name()).collect::<Vec<_>>(),
                ["version", "repo", "order"]
            );
        }
        for fail_at in 1..=2 {
            for refused in [false, true] {
                let mut calls = 0;
                let result = send_prepared(&issue, |_| {
                    calls += 1;
                    if calls != fail_at {
                        return Ok(read_version());
                    }
                    if refused {
                        Ok(Reply::Refused {
                            why: "offline".into(),
                            conflict: None,
                        })
                    } else {
                        Err("offline".into())
                    }
                });
                assert_eq!(calls, fail_at);
                assert!(matches!(result, Err(_) | Ok(Reply::Refused { .. })));
            }
        }
        for invalid in [
            json!({}),
            json!({"milestones":[{"number":5,"title":"2"}],"issues":[]}),
            json!({"milestones":[{"number":2}],"issues":[{"number":9,"milestone":2}]}),
            json!({"milestones":[{"number":2}],"issues":[{"number":12,"milestone":2}]}),
            json!({"milestones":[{"number":2}],"issues":[{"number":12,"milestone":"Hogswatch"}]}),
            json!({"repo":"city/code","milestones":[{"number":2}],"issues":[]}),
        ] {
            let mut calls = 0;
            assert!(
                send_prepared(&issue, |_| {
                    calls += 1;
                    if calls == 1 {
                        Ok(read_version())
                    } else {
                        Ok(Reply::Repo {
                            state: invalid.clone(),
                        })
                    }
                })
                .is_err()
            );
            assert_eq!(calls, 2);
        }
    }

    fn order_needs_exactly_one_numbered_move_and_at_most_one_anchor() {
        use temet_work_core::records::Position;
        let parse = |line: &str| request(&args(line), None, |_| unreachable!());
        for (text, issue, position) in [
            ("order watch --milestone 2", None, Position::End),
            (
                "order watch --milestone 2 --after 6",
                None,
                Position::After(6),
            ),
            (
                "order watch --issue 12 --milestone 2 --before 9",
                Some(12),
                Position::Before(9),
            ),
        ] {
            let req = parse(text).unwrap();
            let Command::Order {
                project,
                edit,
                expect,
            } = &req.command
            else {
                panic!()
            };
            assert_eq!(project.0, "watch");
            assert_eq!(
                (edit.milestone, edit.issue, edit.position),
                (2, issue, position)
            );
            assert_eq!(*expect, None);
            assert!(edit.members.is_empty());
            let wire = serde_json::to_string(&req.command).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&wire).unwrap(), req.command);
        }
        for words in [
            "--milestone 2",
            "watch",
            "watch --milestone",
            "watch --issue 1",
            "watch --milestone 0",
            "watch --milestone Hogswatch",
            "watch --milestone 2 --issue 0",
            "watch --milestone 2 --after 2",
            "watch --milestone 2 --issue 9 --before 9",
            "watch --milestone 2 --after 1 --before 3",
            "watch --milestone 2 --milestone 2",
            "watch --milestone 2 --issue 3 --issue 4",
            "watch --milestone 2 --after 3 --after 4",
            "watch --milestone 2 --before -1",
            "watch --milestone 2 --force",
            "watch --milestone 2 --expect 1",
            "watch --milestone 2 trailing",
        ] {
            assert!(parse(&format!("order {words}")).is_err(), "{words}");
        }
    }

    fn a_milestone_command_reads_its_project_milestone_stage_and_time() {
        use temet_work_core::ids::MilestoneId;
        use temet_work_core::milestone_run::Action;
        let (project, milestone) = (ProjectId::new("watch"), MilestoneId::new("Hogswatch"));
        let now = 1_796_000_000_000;
        for suffix in ["", " --at 18:00"] {
            let line = format!("milestone run watch Hogswatch --until verify-Watch{suffix}");
            let got = milestone_command(&args(&line), now, || Ok(7200)).unwrap();
            assert!(
                matches!(got, Command::RunMilestone { until: Some(name), at_ms, .. }
                if name == "verify-Watch" && at_ms.is_some() != suffix.is_empty())
            );
        }
        let cases = [
            (
                "milestone run watch Hogswatch --until in_review",
                Ok(Command::RunMilestone {
                    guard: Default::default(),
                    project: project.clone(),
                    milestone: milestone.clone(),
                    until: Some("in_review".into()),
                    at_ms: None,
                }),
            ),
            (
                "milestone pause watch Hogswatch --at 2026-12-12@18:00",
                Ok(Command::PauseMilestone {
                    guard: Default::default(),
                    project: project.clone(),
                    milestone: milestone.clone(),
                    at_ms: Some(
                        temet_work_core::milestone_run::parse_at("2026-12-12 18:00", now, 7200)
                            .expect("a time"),
                    ),
                }),
            ),
            (
                "milestone resume watch Hogswatch",
                Ok(Command::ResumeMilestone {
                    guard: Default::default(),
                    project: project.clone(),
                    milestone: milestone.clone(),
                    at_ms: None,
                }),
            ),
            (
                "milestone stop watch Hogswatch",
                Ok(Command::StopMilestone {
                    guard: Default::default(),
                    project: project.clone(),
                    milestone: milestone.clone(),
                    at_ms: None,
                }),
            ),
            (
                "milestone watch Hogswatch --cancel pause",
                Ok(Command::CancelMilestoneAt {
                    guard: Default::default(),
                    project: project.clone(),
                    milestone: milestone.clone(),
                    action: Action::Pause,
                }),
            ),
            (
                "milestone pause watch Hogswatch --until merging",
                Err("--until goes with run"),
            ),
            (
                "milestone pause watch Hogswatch --at soon",
                Err("is not a time"),
            ),
            ("milestone pause watch", Err("takes PROJECT and MILESTONE")),
            (
                "milestone fly watch Hogswatch",
                Err("is not run, resume, pause or stop"),
            ),
            (
                "milestone watch Hogswatch --cancel pause --at 18:00",
                Err("alone"),
            ),
        ];
        for (line, want) in cases {
            let words: Vec<String> = args(line).iter().map(|a| a.replace('@', " ")).collect();
            let got = milestone_command(&words, now, || Ok(7200));
            match want {
                Ok(command) => assert_eq!(got, Ok(command), "{line}"),
                Err(says) => {
                    let why = got.expect_err(line);
                    assert!(why.contains(says), "{line}: {why}");
                }
            }
        }
        assert_eq!(
            request(&args("milestone stop watch Hogswatch"), None, no_files)
                .map(|r| r.command.name()),
            Ok("milestone stop")
        );
        assert!(USAGE.contains("temet-work milestone run|pause|resume|stop"));
    }

    fn the_machine_commands_are_read_into_a_change_and_bad_words_are_refused() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("group set group-1 projects=watch milestones="),
            Ok(Command::Machine {
                change: MachineChange::GroupSet {
                    id: "group-1".into(),
                    name: None,
                    projects: Some(vec!["watch".into()]),
                    milestones: Some(Vec::new()),
                    does: None,
                    agent: None,
                }
            })
        );
        assert_eq!(
            read("project remove clacks"),
            Ok(Command::Machine {
                change: MachineChange::ProjectRemove {
                    id: "clacks".into()
                }
            })
        );
        assert_eq!(
            read("agent add deep runtime=claude model=opus effort=high"),
            Ok(Command::Machine {
                change: MachineChange::AgentAdd {
                    id: "deep".into(),
                    runtime: "claude".into(),
                    model: "opus".into(),
                    effort: Some("high".into()),
                }
            })
        );
        assert!(matches!(
            read("project add github:ankh-morpork/watch --authors 2"),
            Ok(Command::AddProject { print: false, .. })
        ));
        for (line, says) in [
            ("group set group-1", "needs one of"),
            ("group set group-1 colour=red", "takes name, projects"),
            ("group set group-1 projects", "not key=value"),
            ("agent remove", "missing the agent's ID"),
            ("project move a", "takes add, remove or set"),
            ("agent add deep runtime=claude", "needs model"),
        ] {
            let why = read(line).expect_err(line);
            assert!(why.contains(says), "{line}: {why}");
        }
        assert!(USAGE.contains("temet-work group set ID"));
    }

    fn hold_and_resume_are_read_with_no_arguments() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(read("hold"), Ok(Command::Hold));
        assert_eq!(
            read("read-tracker watch"),
            Ok(Command::ReadTracker {
                project: ProjectId::new("watch")
            })
        );
        assert_eq!(read("resume"), Ok(Command::Resume));
        let project = ProjectId::new("watch");
        assert_eq!(
            [
                read("pause watch"),
                read("start watch"),
                read("start watch#12")
            ],
            [
                Ok(Command::PauseProject {
                    project: project.clone()
                }),
                Ok(Command::StartProject { project }),
                Ok(Command::Start {
                    issue: IssueId::new("watch", "12")
                }),
            ]
        );
        assert_eq!(
            read("warm watch plan"),
            Ok(Command::Warm {
                project: ProjectId::new("watch"),
                stage: "plan".into(),
                guard: Default::default(),
            })
        );
        assert_eq!(read("warm watch --off"), read("set watch warm false"));
        for line in ["warm watch plan", "warm watch --off"] {
            let guard = |rest: &str| read(&format!("{line} {rest}")).unwrap().guard().unwrap();
            assert_eq!(
                guard("--expect 4").expect,
                Some(temet_work_core::version::Version::Revision(4))
            );
            assert!(guard("--force").force);
            assert!(read(&format!("{line} --force --expect 4")).is_err());
        }
        for wrong in [
            "warm",
            "warm watch",
            "warm watch --on",
            "warm watch plan now",
        ] {
            let why = read(wrong).expect_err(wrong);
            assert!(why.contains("PROJECT STAGE or PROJECT --off"), "{why}");
        }
        assert!(
            read("hold --json").is_err(),
            "--json goes with status, replay, brief print, issue, ci, change, settings and timeline only"
        );
        assert!(USAGE.contains("temet-work hold ") && USAGE.contains("temet-work resume "));
    }

    fn step_session_commands() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        let step = temet_work_core::model::StepRef {
            issue: IssueId::new("watch", "12"),
            step: 3,
        };
        assert_eq!(
            read("called watch#12:3"),
            Ok(Command::Called { step: step.clone() })
        );
        assert_eq!(read("points watch#12:3"), Ok(Command::Points { step }));
        for case in [
            "called watch#12:0",
            "called watch:3",
            "points watch#12",
            "points watch#12:2 a",
            "points watch#12:2:2",
            "resume-agent carrot --at",
        ] {
            assert!(read(case).is_err(), "{case}")
        }
        assert_eq!(
            read("resume-agent carrot --at 3-abc"),
            Ok(Command::ResumeAgent {
                agent: AgentId::new("carrot"),
                at: Some("3-abc".into())
            })
        );
    }

    fn stop_and_start_each_take_exactly_one_argument_and_are_in_the_usage() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("resume-agent carrot"),
            Ok(Command::ResumeAgent {
                at: None,
                agent: AgentId::new("carrot")
            })
        );
        assert!(read("resume-agent").is_err());
        assert!(read("resume-agent carrot angua").is_err());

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
            "start ankh#1 --stage",
            "start ankh#1 --stage plan extra",
            "start ankh#1 --stage --stage",
            "start ankh#1 --stage plan --stage implement",
        ] {
            let why = read(line).expect_err(line);
            assert!(why.contains("takes exactly one"), "{line}: {why}");
        }
        assert_eq!(
            read("start ankh#1 --stage survey"),
            Ok(Command::StartStage {
                issue: IssueId::new("ankh", "1"),
                stage: "survey".into(),
                guard: Default::default()
            })
        );
        assert!(USAGE.contains("start ISSUE --stage STAGE"));
        assert!(read("start ankh --stage survey").is_err(), "no issue");
        assert!(read("stop author-3 --json").is_err());
        assert!(
            USAGE.contains("temet-work stop AGENT ") && USAGE.contains("temet-work start ISSUE ")
        );
    }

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
                "--json goes with status, replay, brief print, issue, ci, change, settings and timeline only",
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
                labels: Vec::new(),
                part_of: None,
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
                "--part-of",
                "ankh#8",
            ]),
            None,
            no_files,
        )
        .expect("request");
        assert!(matches!(
            linked.command,
            Command::File { body, depends_on, part_of, .. }
                if part_of == Some(IssueId::new("ankh", "8")) && body == "Wind it"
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

    fn the_analysts_commands_and_the_step_and_text_reads_become_their_commands() {
        let parse = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            parse("notes watch#12 --step 2 --as-read"),
            Ok(Command::NotesAsRead {
                issue: IssueId::new("watch", "12"),
                step: 2
            })
        );
        for flags in [
            "--step 2",
            "--as-read",
            "--as-read --step 0",
            "--step x --as-read",
            "--step 2 --as-read --after 1",
            "--step 2 --as-read --search lamp",
            "--step 2 --as-read --kind finding",
            "--step 2 --as-read --as-read",
            "--unknown",
        ] {
            assert!(
                parse(&format!("notes watch#12 {flags}")).is_err(),
                "{flags}"
            );
        }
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
                before: None,
                issue: Some(IssueId::new("ankh", "7")),
                project: None,
                open: false,
            })
        );
        assert_eq!(
            request(&args("steps --project ankh --open"), None, no_files).map(|r| r.command),
            Ok(Command::Steps {
                before: None,
                issue: None,
                project: Some(ProjectId::new("ankh")),
                open: true,
            })
        );
        assert_eq!(
            request(&args("steps ankh#7 --before 35"), None, no_files).map(|r| r.command),
            Ok(Command::Steps {
                issue: Some(IssueId::new("ankh", "7")),
                project: None,
                before: Some(35),
                open: false,
            })
        );
        for refused in [
            "steps",
            "steps ankh#7 --project ankh",
            "steps ankh",
            "steps --project ankh --before 2",
            "steps ankh#7 --before x",
        ] {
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

    fn closed_reads_its_group() {
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        assert_eq!(
            read("closed watch"),
            Ok(Command::Closed {
                group: GroupId::new("watch")
            })
        );
        assert_eq!(
            read("closed -watch"),
            Ok(Command::Closed {
                group: GroupId::new("-watch")
            })
        );
        assert_eq!(
            read("closed --days"),
            Ok(Command::Closed {
                group: GroupId::new("--days")
            })
        );
        assert_eq!(
            read("closed watch --milestone 2"),
            Ok(Command::ClosedMilestone {
                project: ProjectId::new("watch"),
                milestone: 2,
                days: temet_work_core::closed::DEFAULT_DAYS,
            })
        );
        assert_eq!(
            read("closed watch --milestone 2 --days 10"),
            Ok(Command::ClosedMilestone {
                project: ProjectId::new("watch"),
                milestone: 2,
                days: 10,
            })
        );
        assert_eq!(
            read("closed --milestone 2 --days 3 watch"),
            Ok(Command::ClosedMilestone {
                project: ProjectId::new("watch"),
                milestone: 2,
                days: 3,
            })
        );
        assert!(read("closed").is_err_and(|e| e.contains("missing GROUP")));
        for bad in [
            "closed watch extra",
            "closed watch --milestone",
            "closed watch --milestone 0",
            "closed watch --milestone two",
            "closed watch --milestone -1",
            "closed watch --milestone 2 --days",
            "closed watch --milestone 2 --days 0",
            "closed watch --milestone 2 --days -3",
            "closed watch --milestone 2 --days abc",
            "closed watch --milestone 2 --days 999999999999999",
            "closed watch --days 10",
            "closed --milestone 2",
            "closed watch --milestone 2 --milestone 3",
            "closed watch --milestone 2 --days 3 --days 7",
            "closed watch --milestone 2 extra",
            "closed watch --unknown 1",
            "closed watch --milestone 2 --json",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert!(USAGE.contains("\ntemet-work closed GROUP "));
        assert!(USAGE.contains("\ntemet-work closed PROJECT --milestone M [--days N]\n"));
    }

    fn json_asks_for_data_and_is_refused_on_commands_without_a_data_form() {
        for command in ["parts", "help", "-h", "--help", "mcp", "--version"] {
            assert!(
                refuses_json(&args(&format!("{command} --json"))),
                "{command}"
            );
            assert!(!refuses_json(&args(command)), "{command}");
        }
        assert!(!refuses_json(&args("status --json")));
        assert!(!refuses_json(&[]));
        let read = |line: &str| request(&args(line), None, no_files).map(|r| r.command);
        let list = read("list watch").unwrap();
        assert_eq!(
            list,
            Command::List {
                project: ProjectId::new("watch")
            }
        );
        assert_eq!(list.name(), "list");
        assert!(!list.changes() && list.read_by_a_part() && list.issue().is_none());
        for bad in [
            "list",
            "list --json",
            "list watch extra",
            "list watch --role author",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert_eq!(
            read("issue watch#12 --json"),
            Ok(Command::Issue {
                issue: IssueId::new("watch", "12"),
                json: true
            })
        );
        assert_eq!(read("status"), Ok(Command::Status));
        assert_eq!(read("status --json"), Ok(Command::View));
        for line in ["settings radar --json", "settings --json radar"] {
            assert_eq!(
                read(line),
                Ok(Command::Settings {
                    target: temet_work_core::settings::Target::Id("radar".into()),
                    role: None,
                    json: true
                })
            );
        }
        assert!(read("settings --json").is_err());

        for line in [
            "closed watch --json",
            "screen author-1 --json",
            "ready ankh#1 --json",
            "review ankh#1 approve --json",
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

    fn reads_a_plan_from_yaml() {
        assert_eq!(
            request(&args("functions ankh#12"), None, |_| panic!(
                "unexpected file"
            ))
            .unwrap()
            .command,
            Command::Functions {
                issue: IssueId::new("ankh", "12")
            }
        );
        let yaml = "labels: [lamps]\nfunctions: [light_lamp]\ndepends_on: [7, klatch#3]\nchecks:\n  - done_when: the clock strikes thirteen\n    proven_by: listening at midnight\n";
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
        assert_eq!(plan.labels, ["lamps"]);
        assert_eq!(plan.functions, ["light_lamp"]);
        assert_eq!(
            plan.depends_on,
            [IssueId::new("", "7"), IssueId::new("klatch", "3")]
        );
        assert_eq!(plan.finding(), None);
        let none = super::plan(&format!(
            "{yaml}change: none\nfinding: |\n  The clock is right.\n\n  It struck twelve.\n"
        ))
        .unwrap();
        assert_eq!(
            none.finding().map(str::trim_end),
            Some("The clock is right.\n\nIt struck twelve.")
        );
        assert!(super::plan(&format!("{yaml}change: some\n")).is_err());
        let input = args("plan ankh#1 --stages -");
        let reads = std::cell::Cell::new(0);
        let staged = request(&input, Some("refiner-1".into()), |path| {
            assert_eq!(path, Path::new("-"));
            reads.set(reads.get() + 1);
            Ok(format!("{yaml}stages:\n  - name: plan\n  - name: implement\n    checkout: worktree\n    brief: Mend the clock at Pseudopolis Yard\n"))
        })
        .unwrap();
        assert_eq!(reads.get(), 1);
        assert!(
            matches!(staged.command, Command::PlanStages { issue: id, plan: p, stages, expect: None }
            if id == issue && p == plan && stages.len() == 2)
        );
        for bad in [
            "",
            "stages: null",
            "stages: build",
            "stages: {}",
            "stages: []",
            "stages: [null]",
            "stages: [{name: build, typo: true}]",
        ] {
            assert!(
                request(&input, None, |_| Ok(format!("{yaml}{bad}"))).is_err(),
                "{bad}"
            );
        }
        for bad in [
            "plan ankh#1 --stages",
            "plan ankh#1 --stages - --force",
            "plan ankh#1 --stages file",
        ] {
            assert!(request(&args(bad), None, no_files).is_err(), "{bad}");
        }
    }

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
                guard: Default::default(),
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
                guard: Default::default(),
                target: Target::Issue(IssueId::new("radar", "44")),
                role: None,
                key: "model".into()
            }
        );
        let all = request(&args("settings global --role author"), None, no_files).expect("request");
        assert_eq!(
            all.command,
            Command::Settings {
                json: false,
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

    fn a_notes_id_is_a_version_7_uuid_that_sorts_by_when_it_was_made() {
        let args = ["note", "--run", "bell", "-"].map(String::from);
        let note = request(&args, None, |from| {
            assert_eq!(from, Path::new("-"));
            Ok("Watch report\n".into())
        })
        .unwrap();
        assert!(
            matches!(note.command, Command::RunNote { run, text } if run == "bell" && text == "Watch report\n")
        );
        assert!(request(&args[..3], None, |_| panic!("no input")).is_err());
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
