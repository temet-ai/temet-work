//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::brief::{MOST_POINTS, numbered, reply_flags};
use crate::effect::Effect;
use crate::event::{Event, Verdict};
use crate::ids::{
    AgentId, DecisionId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::model::{
    CheckState, Cost, Decision, DecisionKind, Plan, Point, Role, Rule, RuleState, Stage, Step,
};
use crate::settings::{self, Agents, Scope, Target};
use crate::text::{clean, stage};
use crate::world::World;

/// One command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "command", rename_all = "snake_case")]
pub enum Command {
    Tidy {
        project: Option<ProjectId>,
        dry_run: bool,
    },
    /// A project's schedules, read, tested or changed.
    Schedule {
        project: ProjectId,
        #[serde(flatten)]
        verb: crate::schedule::Verb,
    },
    /// A page of changes to one repository.
    Changes {
        project: ProjectId,
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        kind: Option<crate::repository_change::Kind>,
    },
    /// A person supplies a change to this project.
    Emit {
        project: ProjectId,
        detail: crate::repository_change::Detail,
    },
    /// What a repository says about itself, as `temet-work add` reads it, as
    /// JSON of [`crate::files::RepoSays`]. `source` is a folder or a
    /// repository; `path` a checkout of it, when there is one.
    ReadRepo {
        /// The folder or repository.
        source: String,
        /// A checkout of it.
        #[serde(default)]
        path: Option<String>,
    },
    /// A person's: adds a project with `temet-work add`'s answers, as
    /// `temet-work add` does. With `print`, writes nothing and answers with
    /// both files.
    AddProject {
        /// The answers.
        answers: crate::files::AddAnswers,
        /// Whether to write nothing.
        #[serde(default)]
        print: bool,
    },
    /// A person's: changes the machine's projects, groups or agents as an edit of the
    /// machine file would; the daemon checks it as a save, applies it and writes the file.
    Machine {
        /// The edit.
        change: crate::machine::MachineChange,
    },
    /// The state as text.
    Status,
    /// The state as data ([`View`](crate::View)), for a front end.
    View,
    /// The state as data, then again each time it changes, on the same
    /// connection: a front end follows it instead of asking for `view` again and
    /// again. Admitted as `view` is.
    Watch,
    /// The state as a summary ([`crate::follow`]), then each change to it: a line per project,
    /// no issue. Answered with a [`Reply::Changed`](crate::Reply::Changed); the connection then
    /// reads [`Command::Follow`] and [`Command::Unfollow`] and sends no news lines.
    WatchSummary,
    /// On a connection that sent `watch_summary`: also send a project's issues, or an issue's
    /// notes, messages, reviews, checks, use and decisions, and each change to them.
    Follow {
        /// What to send.
        what: crate::follow::Followed,
    },
    /// On a connection that sent `watch_summary`: stop sending what `follow` asked for.
    Unfollow {
        /// What to stop sending.
        what: crate::follow::Followed,
    },
    /// Open milestones and issues of a configured project.
    List {
        project: ProjectId,
    },
    /// A repository's state as the part that holds repositories keeps it, as
    /// JSON, for an outside client that would otherwise read the service
    /// itself (`docs/commands.md`, "Repositories for other clients").
    Repo {
        /// The repository (`OWNER/NAME`).
        repo: String,
    },
    /// Open and recently closed pull requests with their linked issues.
    Pulls {
        project: ProjectId,
    },
    /// One pull request's page at one head commit, as the part that holds
    /// repositories reads it once per head: its files, commits, reviews,
    /// comments, how far it is behind its base, and its failed checks' lines.
    Pull {
        /// The project whose tracker supplies inferred issue links.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        /// The repository (`OWNER/NAME`).
        repo: String,
        /// The pull request's number.
        number: u64,
        /// The head commit the client shows.
        sha: String,
    },
    /// A write to a repository under an id the client chose, made once
    /// ([`crate::write`]). The reply comes before anything is sent.
    Write {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The repository (`OWNER/NAME`).
        repo: String,
        /// The client's id.
        id: String,
        /// The write.
        write: crate::write::Write,
    },
    Functions {
        issue: IssueId,
    },
    /// One issue in full, as text.
    Issue {
        /// The issue.
        issue: IssueId,
        /// Whether to answer with data.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
    },
    /// Every issue a person closed where a group takes issues from, as text.
    Closed {
        /// The group.
        group: GroupId,
    },
    /// Closed issues of one milestone in a project over the last `days` 24-hour
    /// periods, as compact JSON rows.
    ClosedMilestone {
        /// The project.
        project: ProjectId,
        /// The milestone's number.
        milestone: u64,
        /// How many 24-hour periods before the daemon's request time to include.
        #[serde(default = "crate::closed::default_days")]
        days: u64,
    },
    /// What an agent's terminal shows now.
    Screen {
        /// The agent.
        agent: AgentId,
    },
    /// Each open pull request of an issue, whole: the diff from where its branch
    /// left the default branch to its head, or each commit with its id, message
    /// and diff. It changes nothing.
    Change {
        /// The issue.
        issue: IssueId,
        /// Whether to answer with data.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
        /// The one repository to print, for an issue that changes several; every
        /// one when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        /// Each commit in order instead of the whole diff.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_commit: bool,
        /// Paths whose diff the answer leaves out, set by the core for the admitted
        /// sender ([`crate::World::narrowed`]) whatever a client sent.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        hide: Vec<String>,
    },
    /// The configured project containing a folder on one machine.
    ProjectOf {
        /// Where the folder is.
        machine: MachineId,
        /// Its absolute path.
        path: String,
    },
    /// Runtimes, models and agent files at a project's default head.
    Offers {
        /// The project.
        project: ProjectId,
        /// Paths excluded for the admitted sender.
        #[serde(skip)]
        hide: Vec<String>,
    },
    Docs {
        project: ProjectId,
    },
    Sessions {
        project: ProjectId,
    },
    /// A file of a project's repository at a point, or a directory's entries.
    /// It changes nothing.
    Show {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<MachineId>,
        /// The project.
        project: ProjectId,
        /// The path in the repository; empty for its top.
        path: String,
        /// Where to read; the default branch's head when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<At>,
    },
    /// Issue numbers matching every word in the last open tracker listing.
    #[serde(rename(serialize = "search"))]
    SearchIssues {
        /// The project or area.
        project: ProjectId,
        /// Whitespace-separated literal words.
        words: String,
        /// Holdout issue keys excluded for this sender.
        #[serde(skip)]
        hide: std::collections::BTreeSet<String>,
    },
    /// Each line of a project's repository at a point that matches a pattern.
    /// It changes nothing.
    Search {
        /// The project.
        project: ProjectId,
        /// The pattern, an extended regular expression.
        pattern: String,
        /// Where to search; the default branch's head when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<At>,
        /// Paths whose lines the answer leaves out, set by the core for the
        /// admitted sender ([`crate::World::narrowed`]) whatever a client sent:
        /// the scorers' and hidden tests' for an analyst, none for anyone else.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        hide: Vec<String>,
    },
    /// A Rust or JavaScript function, or the places that call it.
    Code {
        /// The repository's project.
        project: ProjectId,
        /// A leaf name, qualified name or file and line.
        query: String,
        /// Whether to list calls instead of the definition.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        callers: bool,
        /// A hexadecimal commit id or prefix, otherwise the default head.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// Paths excluded for the admitted sender, set by the daemon.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        hide: Vec<String>,
    },
    /// Each check of an issue's pull requests with its state, and the output of
    /// each failing one. It changes nothing.
    Ci {
        /// The issue.
        issue: IssueId,
        /// Whether to answer with data.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
    },
    /// A refiner's plan for an issue it is refining.
    Plan {
        /// The issue.
        issue: IssueId,
        /// The plan.
        plan: Plan,
    },
    /// A refiner's plan and the issue stages it proposes together.
    PlanStages {
        issue: IssueId,
        plan: Plan,
        stages: Vec<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<u64>,
    },
    /// The author's pull request is open and the plan's checks hold.
    Ready {
        /// The issue.
        issue: IssueId,
        /// A bare pull request number, for an issue that changes one repository.
        #[serde(default)]
        pull: Option<String>,
        /// The pull request numbers by repository; needed the first time, and
        /// for an issue that changes several repositories.
        #[serde(default)]
        pulls: std::collections::BTreeMap<crate::ids::ProjectId, String>,
        /// The author's replies to the points of the block this ready answers
        /// ([`crate::model::Issue::block_to_answer`]), one for each point, in
        /// their order; none for any other ready.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        replies: Vec<String>,
    },
    /// A reviewer's verdict on the round under review.
    Review {
        /// The issue.
        issue: IssueId,
        /// The verdict.
        verdict: Verdict,
        /// On a block, the plan's checks that do not hold, counted from 1 in the
        /// plan's order; every check left out counts as passed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failed: Vec<usize>,
        /// On a block after round 1, the points of the round before that are
        /// still not dealt with, counted from 1 in its order: each stays open
        /// and joins this block's points. Every point left out is resolved.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        open: Vec<usize>,
    },
    /// Gives a setting a value at one level, for a role or for every role.
    Set {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// Where: `global`, an area, a project, a milestone or an issue.
        target: Target,
        /// The role it is for; every role when none.
        #[serde(default)]
        role: Option<Role>,
        /// The setting.
        key: String,
        /// The value, as typed.
        value: String,
    },
    /// Removes a setting's value at one level, so the next level answers.
    Unset {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// Where.
        target: Target,
        /// The role it was for; every role when none.
        #[serde(default)]
        role: Option<Role>,
        /// The setting.
        key: String,
    },
    /// The version of an exact record, including a setting with no local value.
    Version {
        /// Which record to read.
        target: crate::version::Target,
    },
    /// Every setting in effect at a target, and the level that set each.
    Settings {
        /// Whether to return typed rows with defaults and sources.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
        /// Where.
        target: Target,
        /// The role to read them for.
        #[serde(default)]
        role: Option<Role>,
    },
    /// The arbiter's ruling on a disputed review.
    Rule {
        /// The issue.
        issue: IssueId,
        /// Whether it merges as it is.
        approve: bool,
        /// Why, or what must change.
        reason: String,
        /// The question it rules (`temet-work rule ISSUE --question N -`), with
        /// the ruling as `reason`; none for a disputed review.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<u32>,
    },
    /// An agent working on an issue puts a question to the arbiter
    /// (`temet-work arbitrate ISSUE -`), because it cannot go on without a
    /// decision it may not make. The arbiter's ruling comes back as a message.
    Arbitrate {
        /// The issue.
        issue: IssueId,
        /// The question.
        #[serde(default)]
        text: String,
        /// The options it weighed, if any.
        #[serde(default)]
        options: Vec<String>,
    },
    /// An agent working on an issue sends a message to the agent of another of
    /// its roles (`temet-work tell ISSUE ROLE -`), as a question, an answer or
    /// what it changed. It moves no stage.
    Tell {
        /// The issue.
        issue: IssueId,
        /// The role it is for: refiner, author, reviewer or arbiter.
        #[serde(default)]
        role: String,
        /// What it says.
        #[serde(default)]
        text: String,
    },
    /// Ask another role on this issue for a numbered reply.
    Ask {
        issue: IssueId,
        role: String,
        text: String,
    },
    /// Reply to a peer question on this issue.
    Answer {
        issue: IssueId,
        question: u32,
        text: String,
    },
    /// Read peer questions newest first, strictly before the given number.
    Questions {
        issue: IssueId,
        #[serde(default)]
        before: Option<u32>,
    },
    /// An agent takes the messages waiting for it on its issue while its turn
    /// goes on. The reply is their text and numbers, empty when none waits; none becomes
    /// heard until [`Command::Heard`] confirms it.
    Hear,
    Refusal,
    /// An agent confirms it printed the messages `messages` of its issue, which
    /// [`Command::Hear`] handed out; each still waiting becomes heard.
    Heard {
        /// The messages' numbers.
        #[serde(default)]
        messages: Vec<u32>,
    },
    /// An agent records a choice it made on the issue it works on, as a decision
    /// a person can overturn later. The reply names the new decision.
    Choose {
        /// The issue.
        issue: IssueId,
        /// What was decided, in a line.
        #[serde(default)]
        question: String,
        /// The options weighed: at least two, each once.
        #[serde(default)]
        options: Vec<String>,
        /// The option taken, as written among `options`.
        #[serde(default)]
        took: String,
        /// Why it was taken.
        #[serde(default)]
        why: String,
        /// What overturning it costs: `low`, `medium` or `high`; refused when
        /// none is given.
        #[serde(default)]
        cost: Option<String>,
    },
    RunNote {
        run: String,
        text: String,
    },
    /// Records a note on an open issue: what its writer found, tried and
    /// dropped, or where the work stands. Only an agent working on the issue,
    /// a person or an outside client may; the same id again records nothing.
    Note {
        /// The issue.
        issue: IssueId,
        /// The note's id, a UUID its writer made before sending it.
        id: String,
        /// What it records: `result`, `finding`, `tried` or `handoff`.
        kind: String,
        /// Its text.
        text: String,
        /// The note it replaces, by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaces: Option<String>,
        /// The daemon's number of the step of the issue that wrote it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<u32>,
    },
    /// The original result texts delivered to a step.
    NotesAsRead {
        issue: IssueId,
        step: u32,
    },
    /// The notes on an issue, oldest first, or with `search` the notes across
    /// issues whose words match, newest first. A page at a time: `after` is
    /// where the last page ended.
    Notes {
        /// The issue; none for a search.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// Only notes of this kind.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// Only notes this stage wrote.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<String>,
        /// Words to search every issue's notes for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        /// Only notes on this project's issues, for a search.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        /// Where the last page ended, as its last line said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    PreviewWorkflow {
        #[serde(flatten)]
        edit: crate::workflow::Edit,
    },
    ApplyWorkflow {
        #[serde(flatten)]
        edit: crate::workflow::Edit,
        members: Vec<crate::workflow::Member>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    /// Sets an issue's workflow ([`crate::model::IssueWorkflow`]), replacing the whole record. Only a
    /// person or an outside client may; a set older than the one kept changes nothing, and with
    /// `expect` it is refused unless the kept workflow is the one the client read.
    SetWorkflow {
        /// The issue.
        issue: IssueId,
        /// The submitted stage list, or none to clear the issue's stages.
        stages: Option<Vec<serde_json::Value>>,
        /// Accepted from older clients. The daemon derives ownership from the writer.
        #[serde(default)]
        planned: bool,
        /// Whether the workflow runs by itself; false while it waits for a
        /// person to start each stage.
        #[serde(default = "crate::workflow::automatic")]
        runs: bool,
        /// The name of the last stage that runs by itself, 1 to
        /// [`crate::model::WORKFLOW_UNTIL_CHARS`] characters; none runs the workflow to its end and
        /// clears the stop kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<String>,
        /// When the change was made, in milliseconds since 1970; never 0.
        at_ms: u64,
        /// The `at_ms` of the workflow the client read, 0 when it read none:
        /// the set is refused unless the kept one is still that one and
        /// `at_ms` is after it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<u64>,
        /// Whether to write over the current version.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    /// The workflow kept for one issue, or for every issue of a project.
    Workflow {
        /// The issue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// The project, for every issue of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
    },
    /// Starts a step ([`crate::model::IssueStep`]), one run of a stage of an issue's workflow,
    /// numbered per issue. Refused while a step of the same stage, seat and kind runs under its
    /// lease, and, unless `again`, within a minute of the last start of that stage, seat and kind.
    StartStep {
        /// The issue.
        issue: IssueId,
        /// The name of the workflow's stage it runs.
        stage: String,
        /// The seat of the stage it runs in, such as `reviewer-2`; none for a
        /// stage of one seat.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<String>,
        /// Whether it is a session or a command.
        kind: crate::model::StepKind,
        /// The machine that runs it.
        machine: MachineId,
        /// The client's own fields, kept as they came.
        #[serde(default)]
        body: serde_json::Map<String, serde_json::Value>,
        /// Whether a person asked to run the stage again.
        #[serde(default)]
        again: bool,
        /// The number of the last step of the stage, seat and kind the client
        /// read, 0 for none: the start is refused unless it is still the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<u32>,
        /// The stage brief the step starts with, kept whole in `texts` under
        /// its hash; the step records the hash.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<String>,
        /// The runtime it runs under.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// The model it runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The effort it runs at.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        /// The runtime's id for its session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        /// The agent file the session starts as, 1 to 100 of `A-Za-z0-9._:-`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The commit the step works from, when the client knows it: 40 or 64 hex
        /// digits, kept in place of the one the daemon knows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    },
    /// Sets top-level fields of a step's body; `null` removes one, and a
    /// field it does not name stays. It applies after the step has ended too.
    ChangeStep {
        /// The issue.
        issue: IssueId,
        /// The step's number on the issue.
        step: u32,
        /// The fields to set, or to remove with `null`.
        set: serde_json::Map<String, serde_json::Value>,
        /// The step's `version` the client read: the change is refused
        /// unless the step is still at it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<u64>,
    },
    /// Ends a step with its result.
    EndStep {
        /// The issue.
        issue: IssueId,
        /// The step's number on the issue.
        step: u32,
        /// How it ended.
        result: crate::model::StepResult,
        /// The step's `version` the client read: the end is refused unless
        /// the step is still at it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<u64>,
    },
    /// Renews the lease of each step a machine still runs, three minutes on
    /// from now. It makes no event.
    RenewSteps {
        /// The machine that runs them.
        machine: MachineId,
        /// The steps, by issue and number.
        steps: Vec<crate::model::StepRef>,
    },
    /// One issue's steps, or a project's (with `open`, only those that still
    /// run).
    Steps {
        /// The issue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// The project, for its issues' steps.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        /// Return up to twenty steps numbered below this one on the issue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<u32>,
        /// Only steps that still run.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        open: bool,
    },
    /// Imports one machine's steps on one issue, merged with those imported
    /// before and numbered again from 1 in the order they started. Refused once
    /// the issue has a step started on the daemon.
    ImportSteps {
        /// The issue.
        issue: IssueId,
        /// The machine that kept them.
        machine: MachineId,
        /// Its steps, each with its number there.
        steps: Vec<crate::model::ImportedStep>,
    },
    /// Moves one numbered milestone or issue within a project's saved display order.
    Order {
        /// The project whose tracker supplied the members.
        project: ProjectId,
        /// The movement and its snapshot.
        #[serde(flatten)]
        edit: crate::records::Order,
        /// The selected list's version, or zero for a new list.
        expect: Option<u64>,
    },
    /// Sets a client's record ([`crate::records::Record`]): a JSON body under
    /// a project (`""` for the machine's own), a kind and a key.
    SetRecord {
        /// The project; `""` for the machine's own.
        project: ProjectId,
        /// What kind of record it is.
        kind: String,
        /// Its key within the kind.
        key: String,
        /// The body, JSON of at most [`crate::records::RECORD_BYTES`]; never
        /// null.
        #[serde(default)]
        body: serde_json::Value,
        /// The version the client read, 0 for none: the set is refused unless
        /// the record kept is still at it. Required.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<u64>,
    },
    /// Removes a client's record.
    RemoveRecord {
        /// The project; `""` for the machine's own.
        project: ProjectId,
        /// The record's kind.
        kind: String,
        /// Its key.
        key: String,
        /// The version the client read: the removal is refused unless the
        /// record kept is still at it. Required.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<u64>,
    },
    /// The records of one kind of a project, newest write first, at most
    /// [`crate::records::RECORDS_PAGE`] at a time.
    Records {
        /// The project; `""` for the machine's own.
        project: ProjectId,
        /// The kind.
        kind: String,
        /// Only keys that start with this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// Only records older than this version: the `next` of the last page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<u64>,
    },
    /// Keeps a client's text ([`crate::records::Text`]) under a project and a
    /// key.
    KeepText {
        /// The project; `""` for the machine's own.
        project: ProjectId,
        /// Its key.
        key: String,
        /// The text, at most [`crate::records::TEXT_BYTES`].
        text: String,
        /// The version the client read, 0 for none: the keep is refused unless
        /// the text kept is still at it. Required.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<u64>,
    },
    /// A client's text.
    Text {
        /// The project; `""` for the machine's own.
        project: ProjectId,
        /// Its key.
        key: String,
    },
    /// Takes a project's lease ([`crate::model::ClientLease`]) for `for_ms`:
    /// granted when it is free, lapsed, or held by the same holder already;
    /// refused, naming its holder, otherwise.
    TakeLease {
        /// The project.
        project: ProjectId,
        /// The client's name for the lease.
        kind: String,
        /// The client's key under that name; empty for none.
        #[serde(default)]
        key: String,
        /// The process that takes it.
        holder: crate::model::LeaseHolder,
        /// How long it holds before it lapses, at most
        /// [`crate::model::LEASE_MOST_MS`].
        for_ms: u64,
    },
    /// Renews a lease its holder still holds, `for_ms` on from now. It makes
    /// no event.
    RenewLease {
        /// The project.
        project: ProjectId,
        /// The client's name for the lease.
        kind: String,
        /// The client's key under that name; empty for none.
        #[serde(default)]
        key: String,
        /// The epoch the holder was granted: refused unless it is the
        /// lease's now.
        epoch: u64,
        /// How long it holds from now, at most [`crate::model::LEASE_MOST_MS`].
        for_ms: u64,
    },
    /// Gives a lease up.
    GiveLease {
        /// The project.
        project: ProjectId,
        /// The client's name for the lease.
        kind: String,
        /// The client's key under that name; empty for none.
        #[serde(default)]
        key: String,
        /// The epoch the holder was granted: refused unless it is the
        /// lease's now.
        epoch: u64,
    },
    /// A project's leases that are held now.
    Leases {
        /// The project.
        project: ProjectId,
    },
    /// The daemon's health readings against their budgets, and its problems.
    Health,
    /// Sets or clears a problem an outside client found, which the daemon lists
    /// and tells as its own until it is cleared or not reported for 30 minutes.
    ReportProblem {
        /// The project it is about.
        project: ProjectId,
        /// The client's key for it, as a lease's key is named.
        key: String,
        /// Its line, at most 300 characters; none clears it.
        #[serde(default)]
        problem: Option<String>,
    },
    /// What happened to an issue, oldest first, one line per event, a page at a
    /// time.
    #[serde(alias = "thread")]
    Timeline {
        /// The oldest position of the preceding newest-first page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// The issue.
        issue: IssueId,
        /// Whether to answer with data.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
        /// Where the last page ended, as its last line said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// The runs of an issue, by the stage each belonged to ([`crate::runs`]),
    /// answered with data. Anyone may ask; it changes nothing.
    Runs {
        /// The issue.
        issue: IssueId,
    },
    Merged {
        project: ProjectId,
        label: Option<String>,
        file: Option<String>,
    },
    /// Scores of issues and steps, read from the whole log and grouped
    /// ([`crate::scores`]). Anyone may ask; it changes nothing.
    Scores {
        /// What the steps are grouped by; by stage when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<crate::scores::By>,
        /// Only issues whose first event, and steps that started, on or after
        /// the start of this day, `YYYY-MM-DD`, in the daemon's time zone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<String>,
    },
    /// A person's: builds a project's eval cases ([`crate::cases`]): lists its
    /// merged issues again and tries every unfinished case in a new pass.
    BuildCases {
        /// The project.
        project: ProjectId,
    },
    /// A person's: a project's eval cases, as the store holds them. Holdout cases are
    /// counted but listed only with `holdout`; `case` prints one whole. Refused to every
    /// agent and to any request without the person token.
    Cases {
        /// The project.
        project: ProjectId,
        /// Whether to list the holdout too.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        holdout: bool,
        /// One case to print whole, by key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        case: Option<String>,
        /// Whether to answer as data: `Reply::Done` whose text is the JSON of the listed
        /// [`crate::cases::Case`]s, or of the one [`crate::cases::CaseWhole`].
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
    },
    /// The decisions made on an issue, done or open, oldest first.
    Decisions {
        /// The issue.
        issue: IssueId,
        /// Where the last page ended, as its last line said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// A person's overturn of a decision an agent made.
    Overturn {
        /// The decision, as `status` lists it.
        decision: DecisionId,
        /// The option now preferred, counted from 1 as `status` lists them.
        option: usize,
        /// Why; required.
        reason: String,
    },
    /// A person's answer on a rule proposed from an overturn.
    Proposal {
        /// The rule, as `status` lists it.
        rule: RuleId,
        /// True to keep it, false to drop it.
        keep: bool,
    },
    /// A person's trial of a proposed rule: it ends the briefs of the next
    /// `trial_issues` issues its group starts, then is kept or reverted by how
    /// they compare with as many the group merged before.
    Trial {
        /// The rule, as `status` lists it.
        rule: RuleId,
    },
    /// A person's experiment: a variant tried on a share of one project's new
    /// issues, kept or reverted by their scores ([`crate::experiment`]).
    ExperimentStart {
        /// What it is.
        start: Box<crate::experiment::Start>,
    },
    /// The running and finished experiments, with their results, and the
    /// rule trials among them. Anyone may ask; it changes nothing.
    Experiments,
    /// The notices that last and no person dismissed. Anyone may ask; it changes nothing.
    Notices {
        /// Whether to answer with them as JSON.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        json: bool,
    },
    /// A person hides a notice in every window until its condition clears.
    DismissNotice {
        /// The notice's id.
        id: String,
        /// The version the person read.
        #[serde(flatten)]
        guard: crate::version::Guard,
    },
    /// A person or investigator files an issue, or a refiner files a piece of its issue.
    /// The reply names the new issue.
    File {
        /// The project or area.
        project: ProjectId,
        /// The issue's title.
        title: String,
        /// Its text.
        #[serde(default)]
        body: String,
        /// The requested labels.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
        /// Its milestone; the last of the group's when none is named.
        #[serde(default)]
        milestone: Option<String>,
        /// The issues it waits for, linked in its tracker as blocking it once it
        /// is filed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        depends_on: Vec<IssueId>,
        /// The issue this piece implements.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part_of: Option<IssueId>,
    },
    /// Links an issue in its tracker as blocked by each of `on`, so it waits for
    /// them: a person's, or the refiner's or author's working on the issue. The
    /// world takes the links in as soon as they are made.
    Depend {
        /// The issue that waits.
        issue: IssueId,
        /// The issues it waits for.
        on: Vec<IssueId>,
    },
    /// An investigator says its group's investigation is done.
    Investigated {
        /// The group.
        group: GroupId,
    },
    /// The analyst's: offers one change, with the working-set cases it expects
    /// to fix and to break ([`crate::offering`]).
    Offer {
        /// The offer.
        offer: Box<crate::offering::Offer>,
    },
    /// The analyst says its group's analysis is done.
    Analysed {
        /// The group.
        group: GroupId,
    },
    /// The changes the analyst offered, with what came of each. It changes
    /// nothing.
    Offerings,
    /// A person's read of the prompt for a configured stage.
    Preview {
        issue: String,
        stage: String,
        #[serde(default)]
        json: bool,
    },
    /// The text each stage of `issue`'s workflow gives a session, as JSON
    /// ([`crate::stagetext`]), over the instruction files the sender read; with
    /// no `issue`, one of `project`'s. Anyone may ask; it changes nothing.
    BriefParts {
        /// The project.
        project: ProjectId,
        /// The issue, else the project's newest.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// The instruction files the sender read.
        #[serde(default)]
        files: crate::stagetext::Files,
    },
    /// A person's: overturns an offering's step at `gate`; at `offer`, a
    /// withdrawal.
    OverturnOffering {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The gate.
        gate: crate::offering::Gate,
        /// Why.
        reason: String,
    },
    /// A person's change to an issue's title and to the checks they hold it to,
    /// and whether to send it to a refiner now. A new title is written to the
    /// issue in its tracker before anything is logged.
    Refine {
        /// The issue.
        issue: IssueId,
        /// The new title; none keeps it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The person's checks, replacing those the issue has; an empty list
        /// removes them all, and none keeps them. Each is a done_when and a
        /// proven_by, which may be empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checks: Option<Vec<crate::model::Check>>,
        /// Whether to send it to a refiner now.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        send: bool,
    },
    /// A person asks for the project's tracker to be read now.
    ReadTracker {
        project: ProjectId,
    },
    /// A person holds the daemon: nothing new starts, and agents at work finish
    /// their turn ([`World::held`]).
    Hold,
    /// A person lifts the hold, so work starts again.
    Resume,
    /// A person runs a milestone: its open issues are taken in the order kept, up to the stage
    /// `until` when it names one ([`crate::milestone_run`]). With `at_ms`, at that time.
    RunMilestone {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// The last stage it runs; none runs them all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<String>,
        /// When to do it, in milliseconds since 1970; none does it now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<u64>,
    },
    /// A person pauses a milestone: nothing new starts on it, and agents at work go on.
    PauseMilestone {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// When to do it, in milliseconds since 1970; none does it now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<u64>,
    },
    /// A person lifts a milestone's pause.
    ResumeMilestone {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// When to do it, in milliseconds since 1970; none does it now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<u64>,
    },
    /// A person stops a milestone: its open issues wait for a person, and agents at work finish
    /// their stage.
    StopMilestone {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// When to do it, in milliseconds since 1970; none does it now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<u64>,
    },
    /// A person takes back the time set for an action on a milestone.
    CancelMilestoneAt {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// The action whose time is taken back.
        action: crate::milestone_run::Action,
    },
    /// A person moves an issue to an effective flow stage.
    Move {
        /// The version read, or explicit last-write-wins.
        #[serde(flatten)]
        guard: crate::version::Guard,
        /// The issue.
        issue: IssueId,
        /// The exact move name or a queue alias.
        stage: String,
    },
    Called {
        step: crate::model::StepRef,
    },
    Points {
        step: crate::model::StepRef,
    },
    /// A person resumes an ended agent on its original machine.
    ResumeAgent {
        /// The ended agent whose session to resume.
        agent: AgentId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// A person stops one agent and prevents new starts on its issue.
    Stop {
        /// The agent.
        agent: AgentId,
    },
    /// A person lets agents start again on an issue whose agent a person
    /// stopped. The stopped agent stays stopped.
    Start {
        /// The issue.
        issue: IssueId,
    },
    StartStage {
        issue: IssueId,
        stage: String,
        #[serde(flatten)]
        guard: crate::version::Guard,
    },
    /// A person has a session stage's warm session made now ([`crate::warm`]).
    Warm {
        project: ProjectId,
        stage: String,
        #[serde(flatten)]
        guard: crate::version::Guard,
    },
    /// A person moves a running refiner, reviewer or arbiter onto an issue whose
    /// stage needs that role now ([`World::assignment`]).
    Assign {
        /// The issue it is moved to.
        issue: IssueId,
        /// The agent.
        agent: AgentId,
    },
    /// A person takes a running agent off the issue it works on and stops its
    /// session at once; the issue's stage gets a fresh agent of that role once
    /// it has ended, when it still needs one.
    Unassign {
        /// The issue it works on.
        issue: IssueId,
        /// The agent.
        agent: AgentId,
    },
}

impl Serialize for Command {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Command::serialize(self, serializer)
    }
}

/// The client sends both kinds of search as `search`. Only the tracker reads words.
impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut data = serde_json::Value::deserialize(deserializer)?;
        match data.get("command").and_then(serde_json::Value::as_str) {
            Some("search") if data.get("words").is_some() => {
                if ["pattern", "at", "hide"]
                    .iter()
                    .any(|field| data.get(field).is_some())
                {
                    return Err(D::Error::custom(
                        "issue search takes words without pattern, at or hide",
                    ));
                }
                data["command"] = "search_issues".into();
            }
            Some("search_issues") => {
                return Err(D::Error::custom("use search with project and words"));
            }
            _ => {}
        }
        Command::deserialize(data).map_err(D::Error::custom)
    }
}

/// The point of a repository that [`Command::Show`] and [`Command::Search`] read
/// at, when it is not the default branch's head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    /// The head of the issue's open pull request in that repository.
    Issue(IssueId),
    /// A commit, by its id or the start of it.
    Commit(String),
}

impl At {
    /// Whether a commit id is a hexadecimal object name or a usable prefix.
    pub fn commit_id(id: &str) -> bool {
        (4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// `ISSUE` or `COMMIT` as the command line takes it after `--at`: one that
    /// reads as `project#key` is an issue, anything else a commit.
    pub fn parse(s: &str) -> Self {
        IssueId::parse(s).map_or_else(|| Self::Commit(s.to_string()), Self::Issue)
    }
}

impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Issue(issue) => write!(f, "{issue}"),
            Self::Commit(commit) => f.write_str(commit),
        }
    }
}

/// How long a front end waits for the first view after it sends [`Command::Watch`].
pub const FIRST_VIEW_DEADLINE: Duration = Duration::from_secs(60);

/// How long a front end waits before it connects again after a connection failed or ended,
/// the first time. Each wait after that is twice the one before, up to [`RECONNECT_UP_TO`],
/// and a view that arrives starts it over.
pub const RECONNECT_FROM: Duration = Duration::from_secs(1);

/// The longest a front end waits between two tries to connect.
pub const RECONNECT_UP_TO: Duration = Duration::from_secs(30);

/// How long a front end waits for the daemon's answer to a person's command that changes
/// something, such as `move` or `refine`, before it counts the command as unanswered.
pub const COMMAND_DEADLINE: Duration = Duration::from_secs(30);

impl crate::flow::Facts {
    pub(crate) fn issue_body(&self, body: &str, session: Option<&str>) -> Result<String, String> {
        if self.issue_sections.is_empty() && !self.filed_by {
            return Ok(body.into());
        }
        let mut attribution = None;
        let mut found: Vec<String> = Vec::new();
        let mut fence: Option<char> = None;
        for line in body.lines() {
            let t = line.trim();
            if let Some(c) = t
                .chars()
                .next()
                .filter(|c| matches!(c, '`' | '~') && t.starts_with(&c.to_string().repeat(3)))
            {
                fence = match fence {
                    None => Some(c),
                    Some(open) if open == c => None,
                    other => other,
                };
                continue;
            }
            if fence.is_some() {
                continue;
            }
            if self.filed_by
                && let Some(s) = t.strip_prefix("Filed by session ")
            {
                let id = s.trim().trim_end_matches('.').trim();
                if id.is_empty()
                    || id.chars().any(char::is_whitespace)
                    || attribution.replace(id).is_some()
                {
                    return Err("give one standalone Filed by session ID. line".into());
                }
            }
            let name = t
                .strip_prefix("### ")
                .or_else(|| t.strip_prefix("## "))
                .map(|h| h.trim().trim_end_matches(':').trim().to_lowercase());
            found.extend(name);
        }
        let missing: Vec<_> = self
            .issue_sections
            .iter()
            .filter(|name| !found.contains(&name.to_lowercase()))
            .map(|name| format!("## {name}"))
            .collect();
        if !missing.is_empty() {
            return Err(format!("the issue lacks {}", missing.join(", ")));
        }
        if self.filed_by {
            match (
                session.map(str::trim).filter(|s| !s.is_empty()),
                attribution,
            ) {
                (Some(id), None) => return Ok(format!("Filed by session {id}.\n\n{body}")),
                (Some(id), Some(other)) if id != other => {
                    return Err("Filed by session must name the filing session".into());
                }
                (None, None) => return Err("the issue needs a Filed by session ID. line".into()),
                _ => {}
            }
        }
        Ok(body.to_owned())
    }
}

impl Command {
    /// A function read with a name or source location and an optional commit.
    pub fn code(
        project: ProjectId,
        query: String,
        callers: bool,
        at: Option<String>,
    ) -> Result<Self, String> {
        if query.trim().is_empty() {
            return Err("code needs a function name or FILE:LINE".into());
        }
        if let Some((file, line)) = query.rsplit_once(':')
            && !file.ends_with(':')
            && (file.is_empty() || !matches!(line.parse::<usize>(), Ok(1..)))
        {
            return Err("code needs FILE:LINE with a positive line number".into());
        }
        if let Some(id) = &at
            && !At::commit_id(id)
        {
            return Err("code --at needs a hexadecimal commit id of 4 to 64 characters".into());
        }
        Ok(Self::Code {
            project,
            query,
            callers,
            at,
            hide: Vec::new(),
        })
    }

    /// The issue the command is about; `None` for `Status`.
    pub fn issue(&self) -> Option<&IssueId> {
        match self {
            Self::RunNote { .. }
            | Self::Status
            | Self::View
            | Self::Watch
            | Self::WatchSummary
            | Self::Follow { .. }
            | Self::Unfollow { .. }
            | Self::Health
            | Self::ReportProblem { .. }
            | Self::List { .. }
            | Self::Repo { .. }
            | Self::Pulls { .. }
            | Self::Pull { .. }
            | Self::Write { .. }
            | Self::ReadRepo { .. }
            | Self::AddProject { .. }
            | Self::Machine { .. }
            | Self::Closed { .. }
            | Self::ClosedMilestone { .. }
            | Self::Screen { .. }
            | Self::ProjectOf { .. }
            | Self::Offers { .. }
            | Self::Docs { .. }
            | Self::Sessions { .. }
            | Self::Show { .. }
            | Self::Search { .. }
            | Self::Code { .. }
            | Self::SearchIssues { .. }
            | Self::Set { .. }
            | Self::Unset { .. }
            | Self::Version { .. }
            | Self::Settings { .. }
            | Self::Overturn { .. }
            | Self::Proposal { .. }
            | Self::Trial { .. }
            | Self::ExperimentStart { .. }
            | Self::Experiments
            | Self::Notices { .. }
            | Self::DismissNotice { .. }
            | Self::Investigated { .. }
            | Self::Offer { .. }
            | Self::Analysed { .. }
            | Self::Offerings
            | Self::Preview { .. }
            | Self::BriefParts { .. }
            | Self::OverturnOffering { .. }
            | Self::ReadTracker { .. }
            | Self::Warm { .. }
            | Self::Tidy { .. }
            | Self::Hold
            | Self::Schedule { .. }
            | Self::Changes { .. }
            | Self::Emit { .. }
            | Self::RunMilestone { .. }
            | Self::PauseMilestone { .. }
            | Self::ResumeMilestone { .. }
            | Self::StopMilestone { .. }
            | Self::CancelMilestoneAt { .. }
            | Self::Hear
            | Self::Refusal
            | Self::Heard { .. }
            | Self::Resume
            | Self::RenewSteps { .. }
            | Self::Order { .. }
            | Self::SetRecord { .. }
            | Self::RemoveRecord { .. }
            | Self::Records { .. }
            | Self::KeepText { .. }
            | Self::Text { .. }
            | Self::TakeLease { .. }
            | Self::RenewLease { .. }
            | Self::GiveLease { .. }
            | Self::Leases { .. }
            | Self::Merged { .. }
            | Self::Scores { .. }
            | Self::BuildCases { .. }
            | Self::Cases { .. }
            | Self::ResumeAgent { .. }
            | Self::Stop { .. } => None,
            Self::PreviewWorkflow { edit } | Self::ApplyWorkflow { edit, .. } => Some(&edit.issue),
            Self::File { part_of, .. } => part_of.as_ref(),
            Self::Notes { issue, .. }
            | Self::Workflow { issue, .. }
            | Self::Steps { issue, .. } => issue.as_ref(),
            Self::Called { step } | Self::Points { step } => Some(&step.issue),
            Self::Functions { issue }
            | Self::Issue { issue, .. }
            | Self::NotesAsRead { issue, .. }
            | Self::Change { issue, .. }
            | Self::Ci { issue, .. }
            | Self::Note { issue, .. }
            | Self::SetWorkflow { issue, .. }
            | Self::StartStep { issue, .. }
            | Self::ChangeStep { issue, .. }
            | Self::EndStep { issue, .. }
            | Self::ImportSteps { issue, .. }
            | Self::Timeline { issue, .. }
            | Self::Runs { issue }
            | Self::Decisions { issue, .. }
            | Self::StartStage { issue, .. }
            | Self::Start { issue } => Some(issue),
            Self::Plan { issue, .. }
            | Self::PlanStages { issue, .. }
            | Self::Ready { issue, .. }
            | Self::Review { issue, .. }
            | Self::Rule { issue, .. }
            | Self::Arbitrate { issue, .. }
            | Self::Choose { issue, .. }
            | Self::Tell { issue, .. }
            | Self::Ask { issue, .. }
            | Self::Answer { issue, .. }
            | Self::Questions { issue, .. }
            | Self::Move { issue, .. }
            | Self::Refine { issue, .. }
            | Self::Depend { issue, .. }
            | Self::Assign { issue, .. }
            | Self::Unassign { issue, .. } => Some(issue),
        }
    }
}

/// A command and who sent it. Its `Debug` form hides the secret and the person
/// token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The agent that sent it; `None` for a person.
    pub by: Option<AgentId>,
    /// The secret the sending agent was started with
    /// ([`SECRET_VAR`](crate::launch::SECRET_VAR)), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The person token ([`PERSON_VAR`](crate::launch::PERSON_VAR)), when a
    /// person sent it: a command that changes something and names no agent
    /// needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Set by `temet-work relay`: the request came from another machine. It
    /// says where the request came from and decides nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relayed: bool,
    /// The client id for command progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Set for a read-only run, such as `temet-work mcp --allow read`: a command that
    /// changes something is refused, and so is a read that needs a call an extension
    /// lists in its `acts`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// The command.
    pub command: Command,
}

impl Request {
    /// A request from `by`, or from a person, carrying no secret and no person
    /// token.
    pub fn new(by: Option<AgentId>, command: Command) -> Self {
        Self {
            by,
            secret: None,
            person: None,
            relayed: false,
            client_id: None,
            read_only: false,
            command,
        }
    }
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("by", &self.by)
            .field("secret", &self.secret.as_ref().map(|_| "<hidden>"))
            .field("person", &self.person.as_ref().map(|_| "<hidden>"))
            .field("relayed", &self.relayed)
            .field("read_only", &self.read_only)
            .field("command", &self.command)
            .finish()
    }
}

/// Who a decision is recorded as made by when a person makes it.
pub const PERSON: &str = "person";

/// What a reviewer's verdict names besides approve or block, as the daemon
/// takes it.
struct Judged {
    /// The plan's checks that do not hold, counted from 1.
    failed: Vec<usize>,
    /// The points of the round before that stay open, counted from 1.
    open: Vec<usize>,
    /// Those points' text, in that order, for the block to end with.
    kept: Vec<String>,
}

impl World {
    /// The events a command becomes, in the order they are applied: a plan's
    /// settings come before the plan, so they hold when its author starts.
    pub fn events(&self, by: Option<&AgentId>, command: &Command) -> Result<Vec<Event>, String> {
        self.versioned_events(by, command)
            .map_err(|refusal| refusal.why)
    }

    /// The events a command becomes, with conflict information for the reply.
    pub fn versioned_events(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Vec<Event>, crate::version::Refusal> {
        if matches!(
            command,
            Command::PreviewWorkflow { .. } | Command::ApplyWorkflow { .. }
        ) {
            return Ok(self.workflow_plan(by, command)?.events);
        }
        self.check_version(by, command)?;
        let events = self.events_before_workflow(by, command)?;
        if matches!(command, Command::PlanStages { .. }) {
            return crate::workflow::with_plan(events, self.checked_workflow(command)?)
                .map_err(Into::into);
        }
        Ok(events)
    }

    pub(crate) fn events_before_workflow(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Vec<Event>, String> {
        if let Command::RunNote { run, text } = command {
            if by.is_some()
                || text.trim().is_empty()
                || text.len() > 1_000_000
                || text.contains('\0')
            {
                return Err(
                    "a run result needs 1 to 1000000 bytes of text from its session".into(),
                );
            }
            let mut e = self.live_result(run)?.clone();
            return Ok(e.finish(crate::schedule::ResultOfRun::Passed, self.clock.now_ms));
        }
        if let Command::Heard { messages } = command {
            let Some(agent) = by.and_then(|b| self.agents.get(b)) else {
                return Err("heard is for the agents that work on an issue".into());
            };
            let Some(issue) = agent.issue.as_ref() else {
                return Ok(Vec::new());
            };
            if self.person_stops.contains_key(&agent.id)
                || self
                    .issues
                    .get(issue)
                    .is_some_and(|i| !self.agent_is_active_for_stage(agent, i))
            {
                return Ok(Vec::new());
            }
            return Ok(self
                .unheard(issue, agent.role)
                .into_iter()
                .filter(|m| messages.contains(&m.n) && self.for_reader(m, agent))
                .map(|m| Event::MessageHeard {
                    issue: m.issue.clone(),
                    message: m.n,
                    agent: agent.id.clone(),
                    resumed: false,
                })
                .collect());
        }
        let Some(event) = self.check_after_version(by, command)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        if let Event::PlanWritten { issue, plan } = &event {
            let who = by.map_or_else(|| PERSON.to_string(), |a| a.0.clone());
            let scope = Scope::Task(issue.clone());
            for (key, value) in &plan.settings {
                let role = settings::recorded_role(None, key, &who);
                out.push(Event::SettingSet {
                    scope: scope.clone(),
                    role,
                    key: self.model_key(&scope, role, key)?,
                    value: value.clone(),
                    by: who.clone(),
                });
            }
            let flow_def = self.issue_flow(issue);
            let is_default = self.saved_stages(issue).is_none() && self.flow_of(&issue.project).2;
            if let Some(producer) = flow_def.stage_of(Step::Refine)
                && flow_def.stage_of(Step::Author).is_some()
            {
                let state = self.issues[issue].flow.as_ref();
                let note = self.producer_result_note(
                    issue,
                    by,
                    Role::Refiner,
                    state.map(|f| f.generation),
                );
                let current = self.one_round() || !is_default || state.is_some() || note.is_some();
                let reviews_plan = flow_def
                    .executed_review_stages()
                    .iter()
                    .any(|r| flow_def.is_pre_worktree(&r.name));
                if current
                    && note.is_none()
                    && (reviews_plan || state.is_some_and(|f| f.revised_by.is_some()))
                {
                    return Err(format!(
                        "record your updated plan as a result note first: temet-work note {issue} --kind result -"
                    ));
                }
                if current {
                    out.push(Event::StageEntered {
                        issue: issue.clone(),
                        stage: state.map_or_else(|| producer.name.clone(), |f| f.stage.clone()),
                        source_note: note.map(|n| n.id.clone()),
                    });
                }
            }
        }
        if let Event::NoteWritten { note } = &event
            && note.kind == crate::model::NoteKind::Result
            && note.role() == Some(Role::Author)
            && let Some(i) = self.issues.get(&note.issue)
            && matches!(i.stage, Stage::Working | Stage::Fixing { .. })
            && let Some(flow) = &i.flow
        {
            out.push(Event::StageEntered {
                issue: note.issue.clone(),
                stage: flow.stage.clone(),
                source_note: Some(note.id.clone()),
            });
        }
        if let Event::ReviewFinished {
            issue,
            round,
            verdict: Verdict::Block { .. },
            ..
        } = &event
        {
            out.extend(self.renewal(issue, *round));
        }
        let mut ruled = Vec::new();
        let active_review = match &event {
            Event::DecisionMade { decision } => {
                self.ruling_review(&decision.issue, Some(&decision.by))
            }
            _ => None,
        };
        if let Event::DecisionMade { decision } = &event
            && let DecisionKind::Ruling { approve } = decision.kind
            && (self.one_round() || active_review.is_some())
        {
            if !approve && active_review.is_none_or(|r| !r.pre_worktree) {
                out.extend(self.fresh_author(&decision.issue));
            }
            ruled = self.ruling_messages(decision);
        }
        if let Event::DecisionMade { decision } = &event
            && let DecisionKind::Question { n } = decision.kind
        {
            ruled.extend(
                self.question_answer(decision, n)
                    .map(|message| Event::MessageSent { message }),
            );
        }
        let rule = match &event {
            Event::DecisionOverturned {
                decision,
                to,
                reason,
                by,
            } => self.propose(*decision, *to, reason, by),
            _ => None,
        };
        if let Event::NoteWritten { note } = &event {
            ruled.extend(self.result_edits(note));
        }
        out.push(event);
        out.extend(ruled);
        out.extend(rule.map(|rule| Event::RuleProposed { rule }));
        Ok(out)
    }

    /// The fresh author a block of review round `round` of `issue` calls for,
    /// under the rules before [`Event::LoopRulesChanged`]: when the round sends
    /// the issue back to its author ([`Self::fresh_author`]).
    fn renewal(&self, issue: &IssueId, round: u8) -> Option<Event> {
        let cap = if let Some(review) = self.issues.get(issue)?.active_review() {
            let flow = self.issue_flow(issue);
            if flow.revise_target(&review.stage)? != flow.stage_of(Step::Author)? {
                return None;
            }
            u64::from(flow.stage_by_name(&review.stage)?.review_rounds())
        } else if self.one_round() {
            1
        } else {
            self.old_review_rounds(issue)
        };
        if u64::from(round) >= cap {
            return None;
        }
        self.fresh_author(issue)
    }

    pub(crate) fn ruling_review(
        &self,
        issue: &IssueId,
        by: Option<&AgentId>,
    ) -> Option<&crate::model::ReviewState> {
        let i = self.issues.get(issue)?;
        let agent = by.and_then(|id| self.agents.get(id));
        i.active_reviews().find(|r| {
            r.arbitrating
                && agent.is_none_or(|a| {
                    a.stage.as_ref() == Some(&r.stage) && a.execution == Some(r.generation)
                })
        })
    }

    /// Refuses `rulings` of `issue`'s disputed points unless they rule each
    /// point of its last block once.
    fn check_rulings(
        &self,
        issue: &IssueId,
        review: Option<&crate::model::ReviewState>,
        rulings: &[crate::model::PointRuling],
    ) -> Result<(), String> {
        let count = self
            .issues
            .get(issue)
            .and_then(|i| {
                review
                    .map(|r| r.block_points.len())
                    .filter(|&n| n > 0)
                    .or_else(|| {
                        i.reviews
                            .iter()
                            .rev()
                            .find(|r| r.blocks())
                            .map(|r| r.points.len())
                    })
            })
            .unwrap_or(0);
        for (n, r) in (1..).zip(rulings) {
            if r.point != n {
                return Err(format!(
                    "line {n} of the ruling rules point {}: rule the disputed points 1 to \
                     {count} in order, one line each",
                    r.point
                ));
            }
        }
        if rulings.len() != count {
            return Err(format!(
                "the ruling rules {} points and {issue}'s block has {count}: rule each, one line \
                 each, as \"N upheld: why\" or \"N rejected: why\"",
                rulings.len()
            ));
        }
        Ok(())
    }

    /// A message from the arbiter to each running agent of the ruling's issue
    /// but the arbiter, carrying `decision`'s ruling.
    fn ruling_messages(&self, decision: &Decision) -> Vec<Event> {
        let issue = &decision.issue;
        let first = u32::try_from(self.messages_on(issue).len()).unwrap_or(u32::MAX - 8) + 1;
        let review = self.ruling_review(issue, Some(&decision.by));
        let target = review.and_then(|r| {
            let flow = self.issue_flow(issue);
            flow.revise_target(&r.stage)
                .map(|s| (s.name.clone(), s.is_worktree()))
        });
        let approves = matches!(decision.kind, DecisionKind::Ruling { approve: true });
        let verdict = match (approves, &target) {
            (true, Some(_)) => "it moves to the next stage".to_owned(),
            (true, None) => "it merges".to_owned(),
            (false, Some((stage, _))) => format!("{stage} takes the upheld points"),
            (false, None) => {
                "the author fixes the upheld points, then it merges once CI passes".to_owned()
            }
        };
        [Role::Refiner, Role::Author, Role::Reviewer]
            .into_iter()
            .filter(|role| {
                review.is_none()
                    || (*role == Role::Author
                        && (approves || target.as_ref().is_some_and(|(_, author)| *author)))
            })
            .filter(|role| self.running(issue, *role).is_some())
            .zip(first..)
            .map(|(to, n)| Event::MessageSent {
                message: crate::model::Message {
                    n,
                    issue: issue.clone(),
                    from: decision.by.clone(),
                    from_role: Role::Arbiter,
                    to,
                    text: format!(
                        "{}{issue}, final: {verdict}.\n{}",
                        crate::brief::RULING,
                        decision.reason
                    ),
                    at: 0,
                    heard_by: None,
                    change: None,
                    not_heard: None,
                    peer: None,
                },
            })
            .collect()
    }

    /// The fresh author a send-back of `issue` calls for: when the running
    /// author's latest reading holds at least `fresh_at` tokens of context.
    fn fresh_author(&self, issue: &IssueId) -> Option<Event> {
        let author = self.running(issue, Role::Author)?;
        let tokens = self.readings.get(&author.id)?.context_tokens;
        (tokens >= self.setting_number(issue, None, "fresh_at")).then(|| Event::AuthorRenewed {
            issue: issue.clone(),
            agent: author.id.clone(),
            tokens,
        })
    }

    /// The rule an overturn of `decision` to option index `to` proposes, unless the
    /// decision already has one.
    fn propose(&self, decision: DecisionId, to: usize, reason: &str, by: &str) -> Option<Rule> {
        let d = self.decisions.get(&decision)?;
        if self.rules.values().any(|r| r.decision == decision)
            || matches!(
                d.kind,
                crate::model::DecisionKind::Experiment { .. }
                    | crate::model::DecisionKind::Question { .. }
            )
        {
            return None;
        }
        let preferred = d.options.get(to)?;
        let id = self.rules.keys().next_back().map_or(1, |r| r.0 + 1);
        Some(Rule {
            id: RuleId(id),
            text: format!("{} Prefer: {preferred}. Why: {}", d.question, reason.trim()),
            decision,
            issue: d.issue.clone(),
            decided_by: d.by.clone(),
            overturned_by: by.to_string(),
            state: RuleState::Proposed,
            trial: None,
        })
    }

    /// Why `by` may not change `key` at `scope` for `role` (none: the command names no role). A
    /// person may change any setting anywhere; an agent only what [`settings::Spec`] leaves to
    /// agents, as the refiner of the issue at `scope` while it is refining.
    pub(crate) fn may_set(
        &self,
        by: Option<&AgentId>,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
    ) -> Result<(), String> {
        let Some(by) = by else {
            return Ok(());
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!("{by} is not an agent this daemon started"));
        };
        let spec = settings::spec(key)?;
        let agents = spec.agents;
        if let Agents::MayNot(why) = agents {
            return Err(format!("only a person sets {key}, because {why}"));
        }
        match scope {
            Scope::Task(issue) if agent.role == Role::Refiner && agent.works_on(issue) => {
                if let Some(why) = self.moved_past(agent, "set") {
                    return Err(why);
                }
                match self.issues.get(issue).map(|i| i.stage) {
                    Some(Stage::Refining) => match role {
                        Some(other) if agents == Agents::ForAuthor && other != Role::Author => {
                            Err(format!(
                                "only a person sets {key} for the {}, because the {}s of \
                                 reviewers, arbiters, refiners and investigators are a person's \
                                 to set; a refiner's {key} is for the author",
                                other.name(),
                                spec.key
                            ))
                        }
                        _ => Ok(()),
                    },
                    Some(now) => Err(format!(
                        "{} may change settings of {issue} only while it is refining; \
                         it is {} now",
                        agent.id,
                        stage(now)
                    )),
                    None => Err(format!("there is no issue {issue}")),
                }
            }
            Scope::Task(_) => Err(format!(
                "{} may change settings of the issue it is refining only",
                agent.id
            )),
            _ => Err(format!(
                "{} may change task-level settings only; a wider level is a person's to change",
                agent.id
            )),
        }
    }

    /// The author's replies `ready` sends for `issue`, trimmed, or why they are
    /// refused. The first ready after a block carries exactly one reply for each
    /// of its points; any other ready carries none.
    fn replies(&self, issue: &IssueId, replies: &[String]) -> Result<Vec<String>, String> {
        let replies: Vec<String> = replies
            .iter()
            .map(|r| clean(r).trim().to_string())
            .collect();
        let Some(block) = self.issues.get(issue).and_then(|i| i.block_to_answer()) else {
            if replies.is_empty() {
                return Ok(replies);
            }
            return Err(format!(
                "{issue} has no review point to reply to: replies answer the points of the block \
                 that sent the change back, once, with the first ready after it. Run temet-work \
                 ready {issue} without --reply"
            ));
        };
        if replies.len() == block.points.len() && !replies.iter().any(String::is_empty) {
            return Ok(replies);
        }
        let got = if replies.iter().any(String::is_empty) {
            "one of its replies is empty".to_string()
        } else {
            match replies.len() {
                0 => "it has none".to_string(),
                1 => "it has 1 reply".to_string(),
                n => format!("it has {n} replies"),
            }
        };
        Err(format!(
            "this ready answers review round {round} of {issue}, so it needs exactly one reply for \
             each of the round's points below, in this order, saying what you did about it or why \
             you did not; {got}:\n{points}Run: temet-work ready {issue} {flags}\n\
             In the MCP ready tool, give replies with one entry for each point, in this order.",
            round = block.round,
            points = numbered(&block.points),
            flags = reply_flags(block.points.len()),
        ))
    }

    /// The `review` command's `failed` and `open` for `issue` in round `round`, sorted, with the
    /// points they keep open; or why they are refused: on an approve, a check the plan does not
    /// have, a point in round 1, or a point the round before does not have.
    fn judged(
        &self,
        issue: &IssueId,
        stage: Option<&str>,
        round: u8,
        verdict: &Verdict,
        failed: &[usize],
        open: &[usize],
    ) -> Result<Judged, String> {
        let tidy = |list: &[usize]| {
            let mut list = list.to_vec();
            list.sort_unstable();
            list.dedup();
            list
        };
        let (failed, open) = (tidy(failed), tidy(open));
        if matches!(verdict, Verdict::Approve) {
            if !failed.is_empty() {
                return Err(format!(
                    "an approve passes every check of {issue}; to name a check that does not hold \
                     with --failed, block"
                ));
            }
            if !open.is_empty() {
                return Err(
                    "an approve resolves every point of the round before; to keep a point of it \
                     open with --open, block"
                        .into(),
                );
            }
        }
        let i = self.issues.get(issue);
        let checks = i
            .and_then(|i| i.plan.as_ref())
            .map_or(0, |p| p.checks.len());
        if let Some(n) = failed.iter().find(|n| **n == 0 || **n > checks) {
            return Err(match checks {
                0 => format!("{issue}'s plan has no checks, so --failed {n} names none"),
                1 => format!("{issue}'s plan has 1 check, numbered 1, not {n}"),
                _ => format!("{issue}'s plan has checks 1 to {checks}, not {n}"),
            });
        }
        let before = i.and_then(|i| i.reviews.get(i.previous_review_for(stage, round)?));
        let kept = match (open.first(), before) {
            (None, _) => Vec::new(),
            (Some(_), _) if round <= 1 => {
                return Err(format!(
                    "review round 1 of {issue} has no round before it, so --open names no point; \
                     put what is wrong in the block's points"
                ));
            }
            (Some(n), None) => {
                return Err(format!(
                    "review round {round} of {issue} has no round before it on record, so --open \
                     {n} names no point"
                ));
            }
            (Some(_), Some(before)) => {
                let count = before.points.len();
                if let Some(n) = open.iter().find(|n| **n == 0 || **n > count) {
                    return Err(match count {
                        0 => format!(
                            "review round {} of {issue} raised no points, so --open {n} names none",
                            before.round
                        ),
                        1 => format!(
                            "review round {} of {issue} has 1 point, numbered 1, not {n}",
                            before.round
                        ),
                        _ => format!(
                            "review round {} of {issue} has points 1 to {count}, not {n}",
                            before.round
                        ),
                    });
                }
                open.iter().map(|n| before.points[n - 1].clone()).collect()
            }
        };
        Ok(Judged { failed, open, kept })
    }

    /// A new review point on `issue` as its author is to hear it. On an issue that changes several
    /// repositories, a point that starts `api: ...` names it as the list of pull requests does
    /// (`api (group/api): ...`); any other point is kept as written.
    fn point_repo(&self, issue: &IssueId, point: String) -> String {
        let Some(i) = self.issues.get(issue).filter(|i| self.changes_several(i)) else {
            return point;
        };
        let Some((head, rest)) = point.split_once(':') else {
            return point;
        };
        let repos = self.repos_of(i);
        let Some(repo) = repos.iter().find(|r| r.0 == head.trim()) else {
            return point;
        };
        let rest = rest.trim_start();
        match self.projects.get(repo).map(|p| p.repo.as_str()) {
            Some(name) if !name.is_empty() => format!("{repo} ({name}): {rest}"),
            _ => format!("{repo}: {rest}"),
        }
    }

    /// Why `by` may not run a step command of `role` on `issue`. An agent must
    /// have that role and work on that issue; a person may only rule.
    pub(crate) fn may_step(
        &self,
        by: Option<&AgentId>,
        step: &str,
        role: Role,
        issue: &IssueId,
    ) -> Result<(), String> {
        let owner = role.name();
        let Some(by) = by else {
            return if role == Role::Arbiter {
                Ok(())
            } else {
                Err(format!(
                    "{step} for {issue} is the {owner}'s: a person may not run it; \
                     a person may rule, or set and unset settings"
                ))
            };
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!(
                "{step} for {issue} is the {owner}'s: {by} is not an agent this daemon started"
            ));
        };
        if agent.role == role && agent.works_on(issue) {
            if let Some(why) = self.moved_past(agent, step) {
                return Err(why);
            }
            if let Some(i) = self.issues.get(issue)
                && !self.agent_is_active_for_stage(agent, i)
            {
                return Err(format!(
                    "{step} for {issue} is no longer {}'s: {issue} moved to another stage \
                     execution",
                    agent.id
                ));
            }
            if self.escalated_past(agent) {
                return Err(format!(
                    "{step} for {issue} is no longer {}'s: the issue went back to be fixed \
                     again, and a fresh author takes it at a higher effort or as another agent",
                    agent.id
                ));
            }
            if self.renewed_past(agent) {
                return Err(format!(
                    "{step} for {issue} is no longer {}'s: a review round sent the issue back \
                     while your context was large, and a fresh author takes it from a short brief",
                    agent.id
                ));
            }
            return Ok(());
        }
        if let Some(why) = Self::taken_off(agent, issue) {
            return Err(format!(
                "{step} for {issue} is no longer {}'s: {why}",
                agent.id
            ));
        }
        let working = self
            .agents
            .values()
            .find(|a| a.role == role && a.issue.as_ref() == Some(issue) && !a.unassigned)
            .map_or_else(
                || format!("no {owner} is working on it"),
                |a| format!("{} is working on it", a.id),
            );
        Err(format!(
            "{step} for {issue} is the {owner}'s: {working}; you are {}",
            agent.id
        ))
    }

    /// Why `agent` no longer works on `issue`, when a person took it off: it was
    /// unassigned from it, or moved from it to another issue.
    pub(crate) fn taken_off(agent: &crate::model::Agent, issue: &IssueId) -> Option<String> {
        if agent.unassigned && agent.issue.as_ref() == Some(issue) {
            return Some(format!(
                "a person unassigned {} from it, and its session is being stopped",
                agent.id
            ));
        }
        match (&agent.moved_from, &agent.issue) {
            (Some(from), Some(to)) if from == issue => Some(format!(
                "a person moved {} from it to {to}; work on {to}",
                agent.id
            )),
            _ => None,
        }
    }

    /// The decision a `choose` from `by` records, or why it is refused. Only an agent this daemon
    /// started may record a choice, on the issue it works on; a person is refused. The question,
    /// the options and the option taken are each kept on one line.
    fn choice(&self, by: Option<&AgentId>, command: &Command) -> Result<Decision, String> {
        let Command::Choose {
            issue,
            question,
            options,
            took,
            why,
            cost,
        } = command
        else {
            return Err(format!("{} is not choose", command.name()));
        };
        let Some(by) = by else {
            return Err(format!(
                "choose for {issue} is an agent's: a person decides through settings and \
                 overturns, and a choice recorded as yours would have you overturn yourself"
            ));
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!(
                "choose for {issue} is an agent's that works on it: {by} is not an agent this \
                 daemon started"
            ));
        };
        if let Some(why) = Self::taken_off(agent, issue) {
            return Err(format!(
                "choose for {issue} is for the agents that work on it: {why}"
            ));
        }
        if agent.issue.as_ref() != Some(issue) {
            let holds = agent.issue.as_ref().map_or_else(
                || "works on no issue".to_string(),
                |i| format!("works on {i}"),
            );
            return Err(format!(
                "choose for {issue} is for the agents that work on it: {by} {holds}; record a \
                 choice on the issue you work on"
            ));
        }
        if !self.issues.contains_key(issue) {
            return Err(format!("there is no issue {issue}"));
        }
        if let Some(why) = self.moved_past(agent, "choose") {
            return Err(why);
        }
        let one_line = |text: &str| clean(text).split_whitespace().collect::<Vec<_>>().join(" ");
        let question = one_line(question);
        if question.is_empty() {
            return Err("a choice needs its question: what you decided, in a line".into());
        }
        let options: Vec<String> = options.iter().map(|o| one_line(o)).collect();
        if options.len() < 2 {
            return Err(format!(
                "a choice needs at least two options, since overturning it takes another; this \
                 one has {}",
                options.len()
            ));
        }
        for (n, option) in options.iter().enumerate() {
            if option.is_empty() {
                return Err(format!(
                    "option {} is empty; give each option its text",
                    n + 1
                ));
            }
            if let Some(first) = options[..n].iter().position(|o| o == option) {
                return Err(format!(
                    "option {} repeats option {} ({option}); give each option once",
                    n + 1,
                    first + 1
                ));
            }
        }
        let took = one_line(took);
        let Some(chosen) = options.iter().position(|o| *o == took) else {
            let listed: Vec<String> = options
                .iter()
                .enumerate()
                .map(|(n, o)| format!("{}={o}", n + 1))
                .collect();
            return Err(format!(
                "the option taken, \"{took}\", is not among the options ({}); give the one you \
                 took as written there",
                listed.join(", ")
            ));
        };
        let reason = clean(why).trim().to_string();
        if reason.is_empty() {
            return Err("a choice needs its reason: why you took that option".into());
        }
        let given = cost.as_deref().map(str::trim);
        let cost = match given.map(str::to_ascii_lowercase).as_deref() {
            Some("low") => Cost::Low,
            Some("medium") => Cost::Medium,
            Some("high") => Cost::High,
            None | Some("") => {
                return Err(
                    "a choice needs its cost to undo: low, medium or high, so that every \
                     decision a person reads can be ordered by what overturning it costs"
                        .into(),
                );
            }
            Some(_) => {
                return Err(format!(
                    "{} is not a cost to undo; give low, medium or high",
                    given.unwrap_or_default()
                ));
            }
        };
        let id = self.next_decision();
        Ok(Decision {
            id: DecisionId(id),
            issue: issue.clone(),
            by: by.clone(),
            kind: DecisionKind::Choice,
            question,
            options,
            chosen,
            reason,
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: Some(cost),
            point: Some(Point::Merge),
        })
    }

    /// The investigator `by` names, with its group, when it runs its group's
    /// investigation; why `step` is not `by`'s otherwise.
    fn investigator(
        &self,
        by: Option<&AgentId>,
        step: &str,
    ) -> Result<&crate::model::Group, String> {
        let Some(by) = by else {
            return Err(format!(
                "{step} is a group's investigator's: a person may not run it"
            ));
        };
        let agent = self.agents.get(by).ok_or_else(|| {
            format!("{step} is an investigator's: {by} is not an agent this daemon started")
        })?;
        if agent.role != Role::Investigator {
            return Err(format!(
                "{step} is an investigator's: {by} is the {} of {}",
                agent.role.name(),
                agent
                    .issue
                    .as_ref()
                    .map_or_else(|| agent.group.to_string(), ToString::to_string)
            ));
        }
        match self.investigating(&agent.group) {
            Some(i) if i.agent == *by && !i.done => self
                .groups
                .get(&agent.group)
                .ok_or_else(|| format!("there is no group {}", agent.group)),
            _ => Err(format!(
                "{step} is the running investigator's: {by}'s investigation of {} is over",
                agent.group
            )),
        }
    }

    /// The filing requested by a person, investigator or refiner.
    /// A piece stays in its parent's project and group.
    pub fn filing(&self, by: Option<&AgentId>, command: &Command) -> Result<Effect, String> {
        let Command::File {
            project,
            title,
            body,
            milestone,
            labels,
            depends_on,
            part_of,
        } = command
        else {
            return Err(format!("{} is not file", command.name()));
        };
        let parent = if let Some(id) = part_of {
            if by.is_none() {
                return Err("file --part-of is the issue's refiner's".into());
            }
            self.may_step(by, "file --part-of", Role::Refiner, id)?;
            let parent = self
                .issues
                .get(id)
                .ok_or_else(|| format!("there is no issue {id}"))?;
            if parent.stage != Stage::Refining {
                return Err(format!("{id} is not refining; its pieces cannot be filed"));
            }
            if &id.project != project {
                return Err(format!("a piece of {id} must be filed in {}", id.project));
            }
            Some(parent)
        } else {
            None
        };
        let group = if by.is_none() {
            if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
                return Err(format!("{project} is no configured project or area"));
            }
            None
        } else if let Some(parent) = parent {
            Some(
                parent
                    .group
                    .as_ref()
                    .and_then(|id| self.groups.get(id))
                    .ok_or_else(|| format!("{} has no group", parent.id))?,
            )
        } else {
            if by
                .and_then(|id| self.agents.get(id))
                .is_some_and(|a| a.role == Role::Refiner)
            {
                return Err("a refiner files pieces with --part-of ISSUE".into());
            }
            Some(self.investigator(by, "file")?)
        };
        let title = title.trim();
        if title.is_empty() {
            return Err("an issue needs a title".into());
        }
        if let Some(group) = group
            && let sources = self.group_sources(group)
            && !sources.contains(project)
        {
            let list: Vec<String> = sources.iter().map(ToString::to_string).collect();
            return Err(format!(
                "{} takes no issues from {project}; it files in: {}",
                group.id,
                if list.is_empty() {
                    "none".into()
                } else {
                    list.join(", ")
                }
            ));
        }
        let milestone = milestone
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(MilestoneId::new)
            .or_else(|| match parent {
                Some(issue) => issue.milestone.clone(),
                None => group.and_then(|g| self.filing_milestone(g)),
            });
        if group.is_none()
            && let Some(m) = &milestone
            && !self
                .milestones
                .get(project)
                .is_some_and(|open| open.contains_key(m))
            && !self
                .issues
                .values()
                .any(|i| &i.id.project == project && i.milestone.as_ref() == Some(m))
        {
            return Err(format!("{project} has no milestone {m}"));
        }
        if let Some(group) = group
            && !group.milestones.is_empty()
            && milestone
                .as_ref()
                .is_none_or(|m| !group.milestones.contains(m))
        {
            let list: Vec<String> = group.milestones.iter().map(ToString::to_string).collect();
            let reason = match milestone {
                Some(m) => format!("does not take milestone {m}"),
                None => "requires a milestone".into(),
            };
            return Err(format!(
                "{} {reason}; it takes: {}",
                group.id,
                list.join(", ")
            ));
        }
        let same = |t: &str| t.trim().eq_ignore_ascii_case(title);
        let titled = || {
            self.issues
                .values()
                .filter(|i| &i.id.project == project && same(&i.title))
        };
        if let Some(open) = titled().find(|i| i.stage != Stage::Done) {
            return Err(format!(
                "{} is open with the title \"{}\" already; file an issue no open one covers",
                open.id, open.title
            ));
        }
        if let Some(closed) = titled().find(|i| i.closed_by_a_person()) {
            return Err(format!(
                "{} was closed by a person with the title \"{}\"; do not file it again: a person \
                 who wants it built reopens it",
                closed.id, closed.title
            ));
        }
        for on in depends_on {
            self.may_wait_for(on)?;
        }
        let mut depends: Vec<IssueId> = Vec::with_capacity(depends_on.len());
        for on in depends_on {
            if !depends.contains(on) {
                depends.push(on.clone());
            }
        }
        Ok(Effect::File {
            labels: labels.clone(),
            group: group.map_or_else(|| GroupId::new(""), |g| g.id.clone()),
            agent: by.cloned().unwrap_or_else(|| AgentId::new(PERSON)),
            source: project.clone(),
            title: title.to_string(),
            body: self.issue_format(project).issue_body(
                body,
                by.and_then(|id| self.agents.get(id)?.session_id.as_deref()),
            )?,
            milestone,
            depends_on: depends,
            part_of: part_of.clone(),
        })
    }

    /// Why an issue may not be linked as waiting for `on`: its project or area
    /// is not configured, so no tracker can name it.
    fn may_wait_for(&self, on: &IssueId) -> Result<(), String> {
        if self.projects.contains_key(&on.project) || self.areas.contains_key(&on.project) {
            return Ok(());
        }
        Err(format!(
            "{on} is in {}, which is no configured project or area",
            on.project
        ))
    }

    /// The links a `depend` command becomes, one per issue not yet waited for, or why it is refused.
    /// A person may link any open issue; an agent its own issue as refiner or author, or as
    /// investigator one its investigation filed. Never an issue to itself or an unconfigured project.
    pub fn depending(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Vec<Effect>, String> {
        let Command::Depend { issue, on } = command else {
            return Err(format!("{} is not depend", command.name()));
        };
        if let Some(by) = by {
            let whose = format!(
                "depend on {issue} is a person's, its refiner's or author's, or the running \
                 investigator's that filed it"
            );
            let agent = self
                .agents
                .get(by)
                .ok_or_else(|| format!("{whose}: {by} is not an agent this daemon started"))?;
            let filed = agent.role == Role::Investigator
                && self
                    .investigating(&agent.group)
                    .is_some_and(|i| i.agent == *by && !i.done && i.filed.contains(issue));
            let works = (matches!(agent.role, Role::Refiner | Role::Author)
                && agent.works_on(issue)
                && Self::taken_off(agent, issue).is_none())
                || filed;
            if !works {
                return Err(format!(
                    "{whose}: {by} is the {} of {}",
                    agent.role.name(),
                    agent
                        .issue
                        .as_ref()
                        .map_or_else(|| agent.group.to_string(), ToString::to_string)
                ));
            }
        }
        let i = self
            .issues
            .get(issue)
            .ok_or_else(|| format!("there is no issue {issue}"))?;
        if i.stage == Stage::Done {
            return Err(format!("{issue} is done; it waits for nothing"));
        }
        if on.is_empty() {
            return Err(format!("depend names no issue for {issue} to wait for"));
        }
        let mut effects = Vec::new();
        for o in on {
            if o == issue {
                return Err(format!("{issue} cannot wait for itself"));
            }
            self.may_wait_for(o)?;
            let new = Effect::BlockedBy {
                issue: issue.clone(),
                on: o.clone(),
            };
            if !i.depends_on.contains(o) && !effects.contains(&new) {
                effects.push(new);
            }
        }
        Ok(effects)
    }

    /// The event a command becomes, or why the loop refuses it. A command that
    /// only reads, such as `Status`, becomes no event.
    pub fn check(&self, by: Option<&AgentId>, command: &Command) -> Result<Option<Event>, String> {
        if matches!(command, Command::PlanStages { .. }) {
            return Ok(self.events(by, command)?.pop());
        }
        self.check_version(by, command)
            .map_err(|refusal| refusal.why)?;
        self.check_after_version(by, command)
    }

    fn check_after_version(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Option<Event>, String> {
        let at = |issue: &IssueId| {
            self.issues
                .get(issue)
                .map(|i| i.stage)
                .ok_or_else(|| format!("there is no issue {issue}"))
        };
        let refuse = |issue: &IssueId, now: Stage, wanted: &str| {
            Err(format!("{issue} is {}, not {wanted}", stage(now)))
        };
        if let Some(by) = by
            && (command.changes() || matches!(command, Command::Hear))
            && self.person_stops.contains_key(by)
        {
            return Err(format!(
                "{by} was stopped by a person, so it takes no further step; its session is \
                 being stopped"
            ));
        }
        let event = match command {
            Command::Schedule { project, verb } => return self.schedule_event(by, project, verb),
            Command::Changes { project, after, .. } => {
                self.configured(project)?;
                if after
                    .as_ref()
                    .is_some_and(|a| a.is_empty() || a.len() > 512)
                {
                    return Err("invalid change cursor".into());
                }
                return Ok(None);
            }
            Command::Emit { project, detail } => {
                if by.is_some() {
                    return Err("only a person can emit a change".into());
                }
                self.emit(project, detail)?
            }
            Command::ReadRepo { .. } => return Ok(None),
            Command::Refusal => {
                let a = by
                    .and_then(|id| self.agents.get(id))
                    .filter(|a| {
                        a.state != crate::model::AgentState::Ended
                            && a.secret_digest.is_some()
                            && a.issue.is_some()
                    })
                    .ok_or("a refusal needs a signed-in live agent on an issue")?;
                Event::AgentRefusal {
                    agent: a.id.clone(),
                }
            }
            Command::Hear | Command::Heard { .. } => {
                return match by {
                    Some(_) => Ok(None),
                    None => Err(
                        "hear is for the agents that work on an issue: a person reads \
                                 messages with temet-work thread"
                            .into(),
                    ),
                };
            }
            Command::AddProject { .. } => {
                if let Some(by) = by {
                    return Err(format!(
                        "adding a project is a person's: {by} is an agent, and the machine file \
                         says what this machine runs"
                    ));
                }
                return Ok(None);
            }
            Command::Machine { change } => {
                if let Some(by) = by {
                    return Err(format!(
                        "{} is a person's: {by} is an agent, and the machine file says what \
                         this machine runs",
                        change.name()
                    ));
                }
                return match self.machine_refusal(change) {
                    Some(why) => Err(why),
                    None => Ok(None),
                };
            }
            Command::Status
            | Command::View
            | Command::Watch
            | Command::WatchSummary
            | Command::Follow { .. }
            | Command::Unfollow { .. }
            | Command::Health
            | Command::ReportProblem { .. }
            | Command::Screen { .. } => {
                return Ok(None);
            }
            Command::List { project } => {
                if !self.projects.contains_key(project) {
                    return Err(format!("there is no project {project}"));
                }
                return Ok(None);
            }
            Command::Repo { repo } => {
                if let Some(why) = crate::write::repo_refusal(repo) {
                    return Err(why);
                }
                return Ok(None);
            }
            Command::Pull { repo, sha, .. } => {
                if let Some(why) =
                    crate::write::repo_refusal(repo).or_else(|| crate::write::sha_refusal(sha))
                {
                    return Err(why);
                }
                return Ok(None);
            }
            Command::Write {
                repo, id, write, ..
            } => {
                if let Some(by) = by {
                    return Err(format!(
                        "a write is an outside client's or a person's: {by} is an agent, and \
                         its issue's own commands change the tracker and the code host"
                    ));
                }
                if let Some(why) = crate::write::id_refusal(id)
                    .or_else(|| crate::write::repo_refusal(repo))
                    .or_else(|| write.refusal())
                {
                    return Err(why);
                }
                if let Some(known) = self.writes.get(id) {
                    if crate::version::same_repository(&known.repo, repo) && known.write == *write {
                        return Ok(None);
                    }
                    return Err(format!(
                        "write {id} was sent before with another write; an id names one write"
                    ));
                }
                if let crate::write::Write::Issue { body, workflow, .. } = write {
                    let project = self.issue_target(repo)?;
                    if let Some(project) = &project {
                        self.issue_format(project).issue_body(body, None)?;
                    }
                    if let Some(initial) = workflow {
                        let project = project.ok_or_else(|| {
                            format!("a workflow needs an active project tracking {repo}")
                        })?;
                        self.validate_initial_workflow(
                            &initial.command(IssueId::new(project.0, ""), self.clock.now_ms),
                        )?;
                    }
                }
                if matches!(write, crate::write::Write::Image { .. }) {
                    self.image_branch_for(repo)?;
                }
                Event::WriteAsked {
                    id: id.clone(),
                    repo: repo.clone(),
                    write: write.clone(),
                }
            }
            Command::Closed { group } => {
                if !self.groups.contains_key(group) {
                    return Err(format!("there is no group {group}"));
                }
                return Ok(None);
            }
            Command::ClosedMilestone {
                project,
                milestone,
                days,
            } => {
                crate::closed::cutoff_ms(self.clock.now_ms, *milestone, *days)?;
                self.tracker_repo(project)?;
                return Ok(None);
            }
            Command::File { .. } => {
                self.filing(by, command)?;
                return Ok(None);
            }
            Command::Depend { .. } => {
                self.depending(by, command)?;
                return Ok(None);
            }
            Command::Investigated { group } => {
                let g = self.investigator(by, "investigated")?;
                if &g.id != group {
                    return Err(format!(
                        "investigated {group}: you investigate for {}, not {group}",
                        g.id
                    ));
                }
                Event::Investigated {
                    group: group.clone(),
                    agent: by.cloned().unwrap_or_else(|| AgentId::new(PERSON)),
                }
            }
            Command::Analysed { group } => {
                let a = self.analyst(by, "analysed")?;
                if &a.group != group {
                    return Err(format!(
                        "analysed {group}: you analyse for {}, not {group}",
                        a.group
                    ));
                }
                Event::Analysed {
                    group: group.clone(),
                    agent: a.agent.clone(),
                }
            }
            Command::Offer { offer } => {
                self.offer_offering(by, offer, self.activity.as_of_ms().unwrap_or(0))?
            }
            Command::Offerings | Command::Preview { .. } | Command::BriefParts { .. } => {
                return Ok(None);
            }
            Command::OverturnOffering { id, gate, reason } => self.overturn_offering(
                by,
                *id,
                *gate,
                reason,
                self.activity.as_of_ms().unwrap_or(0),
            )?,
            Command::Questions {
                before: Some(0), ..
            } => return Err("before must be a positive question number".into()),
            Command::Questions { issue, .. }
            | Command::Functions { issue }
            | Command::Issue { issue, .. }
            | Command::Change { issue, .. }
            | Command::Ci { issue, .. }
            | Command::Timeline { issue, .. }
            | Command::Runs { issue }
            | Command::Decisions { issue, .. } => {
                at(issue)?;
                return Ok(None);
            }
            Command::Merged { project, .. } => {
                if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
                    return Err(format!("unknown project {project}"));
                }
                return Ok(None);
            }
            Command::Scores { since, .. } => {
                if let Some(date) = since {
                    crate::scores::since_ms(date, 0)?;
                }
                return Ok(None);
            }
            Command::Experiments | Command::Notices { .. } => return Ok(None),
            Command::DismissNotice { id, .. } => {
                if let Some(by) = by {
                    return Err(format!(
                        "{} is a person's: {by} is an agent",
                        command.name()
                    ));
                }
                self.notice_dismissed(id)?
            }
            Command::Cases { project, .. } => {
                self.case_project(project)?;
                return Ok(None);
            }
            Command::BuildCases { project } => {
                if let Some(by) = by {
                    return Err(format!(
                        "cases build is a person's: {by} is an agent, and no agent builds eval \
                         cases"
                    ));
                }
                self.case_project(project)?;
                Event::CasesAsked {
                    project: project.clone(),
                }
            }
            Command::NotesAsRead { issue, .. } => {
                at(issue)?;
                return Ok(None);
            }
            Command::Notes {
                issue,
                kind,
                search,
                project,
                ..
            } => {
                if let Some(kind) = kind {
                    crate::model::NoteKind::parse(kind)?;
                }
                match (issue, search) {
                    (Some(issue), None) => {
                        at(issue)?;
                    }
                    (None, Some(words)) if !words.trim().is_empty() => {}
                    (Some(_), Some(_)) => {
                        return Err("notes takes an issue or --search, not both".into());
                    }
                    _ => return Err("notes needs an issue, or --search and its words".into()),
                }
                if let Some(p) = project
                    && !self.projects.contains_key(p)
                {
                    return Err(format!("there is no project {p}"));
                }
                return Ok(None);
            }
            Command::RunNote { .. } => return Err("use note --run for a scheduled session".into()),
            Command::Note { .. } => match self.note(by, command)? {
                Some(note) => Event::NoteWritten { note },
                None => return Ok(None),
            },
            Command::PreviewWorkflow { .. } | Command::ApplyWorkflow { .. } => {
                return Err("workflow controls require a batch".into());
            }
            Command::SetWorkflow { issue, .. } => {
                at(issue)?;
                self.checked_workflow(command)?
            }
            Command::Workflow { issue, project } => {
                crate::workflow::read_refusal(issue.as_ref(), project.as_ref())?;
                return Ok(None);
            }
            Command::StartStep { .. } => Event::StepStarted {
                step: self.start_step(by, command)?,
            },
            Command::ChangeStep { .. } => match self.change_step(by, command)? {
                crate::steps::Changed::Kept(step) => Event::StepChanged { step },
                crate::steps::Changed::Same(_) => return Ok(None),
            },
            Command::EndStep { .. } => match self.end_step(by, command)? {
                crate::steps::Changed::Kept(step) => Event::StepEnded { step },
                crate::steps::Changed::Same(_) => return Ok(None),
            },
            Command::RenewSteps { .. } => {
                crate::steps::writer_refusal(by, command)?;
                return Ok(None);
            }
            Command::Called { step } | Command::Points { step } => {
                step.validate()?;
                return Ok(None);
            }
            Command::Steps { issue, project, .. } => {
                crate::steps::read_refusal(issue.as_ref(), project.as_ref())?;
                return Ok(None);
            }
            Command::Order { .. }
            | Command::SetRecord { .. }
            | Command::RemoveRecord { .. }
            | Command::KeepText { .. } => {
                return Err(format!(
                    "{} is kept by the daemon's host, which holds what it writes: send it to \
                     the daemon",
                    command.name()
                ));
            }
            Command::Records { .. } | Command::Text { .. } => {
                crate::records::read_refusal(command)?;
                return Ok(None);
            }
            Command::ImportSteps { issue, .. } => match self.import_steps(by, command)? {
                Some(steps) => Event::StepsImported {
                    issue: issue.clone(),
                    steps,
                },
                None => return Ok(None),
            },
            Command::TakeLease { .. } => match self.take_lease(by, command)? {
                crate::leases::Took::New(lease) => Event::LeaseTaken { lease },
                crate::leases::Took::Again(_) => return Ok(None),
            },
            Command::RenewLease { .. } => {
                self.renew_lease(by, command)?;
                return Ok(None);
            }
            Command::GiveLease { .. } => match self.give_lease(by, command)? {
                Some(lease) => Event::LeaseGiven { lease },
                None => return Ok(None),
            },
            Command::Leases { .. } => return Ok(None),
            Command::ProjectOf { machine, path } => {
                if machine.0.trim().is_empty() || machine.0.chars().any(char::is_control) {
                    return Err("project-of needs a machine".into());
                }
                if !std::path::Path::new(path).is_absolute() || path.contains('\0') {
                    return Err("project-of needs an absolute path".into());
                }
                return Ok(None);
            }
            Command::SearchIssues { words, .. } => {
                if words.trim().is_empty() {
                    return Err("issue search needs at least one word".into());
                }
                return Ok(None);
            }
            Command::Pulls { project }
            | Command::Docs { project }
            | Command::Sessions { project }
            | Command::Show { project, .. }
            | Command::Offers { project, .. }
            | Command::Search { project, .. }
            | Command::Code { project, .. } => {
                if !self.projects.contains_key(project) {
                    let mut known: Vec<String> =
                        self.projects.keys().map(ToString::to_string).collect();
                    known.sort();
                    return Err(format!(
                        "there is no project {project}; the projects are: {}",
                        if known.is_empty() {
                            "none".to_string()
                        } else {
                            known.join(", ")
                        }
                    ));
                }
                if let Command::Show {
                    on: Some(machine),
                    at,
                    path,
                    ..
                } = command
                {
                    if at.is_some() {
                        return Err("show takes either --on or --at".into());
                    }
                    if machine.0.trim().is_empty() || path.is_empty() {
                        return Err("show --on needs a machine and a path".into());
                    }
                }
                if let Command::Show {
                    at: Some(At::Issue(issue)),
                    ..
                }
                | Command::Search {
                    at: Some(At::Issue(issue)),
                    ..
                } = command
                {
                    at(issue)?;
                }
                return Ok(None);
            }
            Command::Plan { issue, plan } | Command::PlanStages { issue, plan, .. } => {
                self.may_step(by, "plan", Role::Refiner, issue)?;
                let now = at(issue)?;
                if now != Stage::Refining {
                    return refuse(issue, now, "refining");
                }
                if plan.checks.is_empty() {
                    return Err("a plan needs at least one check".into());
                }
                let task = Scope::Task(issue.clone());
                let who = by.map_or_else(|| PERSON.to_string(), |a| a.0.clone());
                let mut bound: std::collections::BTreeMap<String, &str> = Default::default();
                for (key, value) in &plan.settings {
                    let role = settings::recorded_role(None, key, &who);
                    let at = self
                        .may_set(by, &task, None, key)
                        .and_then(|()| settings::check_level(key, task.level()))
                        .and_then(|()| settings::check_value(key, value))
                        .and_then(|()| self.check_choice(key, value))
                        .and_then(|()| self.model_key(&task, role, key))
                        .and_then(|at| self.check_task_value(issue, role, &at, value).map(|()| at))
                        .map_err(|e| format!("the plan's settings: {e}"))?;
                    if let Some(other) = bound.insert(at.clone(), key) {
                        return Err(format!(
                            "the plan's settings: {other} and {key} are both {at}; give one"
                        ));
                    }
                }
                let mut plan = plan.clone();
                for names in [&mut plan.labels, &mut plan.functions] {
                    for name in names.iter_mut() {
                        if name.trim().is_empty()
                            || name.contains(char::is_control)
                            || name.contains(['\u{2028}', '\u{2029}'])
                        {
                            return Err("a label or function needs a single nonempty name".into());
                        }
                        *name = name.trim().to_owned();
                    }
                    names.sort();
                    names.dedup();
                }
                for on in &mut plan.depends_on {
                    if on.project.0.is_empty() {
                        on.project = issue.project.clone();
                    }
                    if on == issue {
                        return Err(format!("{issue} cannot wait for itself"));
                    }
                    if on.key.is_empty()
                        || on.key.parse::<u64>() == Ok(0)
                        || !on.key.starts_with(|c: char| c.is_ascii_alphanumeric())
                        || !on
                            .key
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                        || on.project.0.contains('#')
                        || on.project.0.contains(char::is_whitespace)
                    {
                        return Err(format!("invalid dependency {on}"));
                    }
                    self.may_wait_for(on)?;
                }
                plan.depends_on.sort();
                plan.depends_on.dedup();
                for c in &mut plan.checks {
                    c.done_when = clean(&c.done_when);
                    c.proven_by = clean(&c.proven_by);
                }
                if let Some(c) = plan
                    .checks
                    .iter()
                    .find(|c| c.done_when.trim().is_empty() || c.proven_by.trim().is_empty())
                {
                    return Err(format!(
                        "every check needs done_when and proven_by; one has done_when {:?} and proven_by {:?}",
                        c.done_when, c.proven_by
                    ));
                }
                if let Some(command) = plan.bug_test.as_mut() {
                    *command = clean(command).trim().to_string();
                    if command.is_empty() {
                        return Err("the plan's bug_test is empty; give the shell command that \
                                    runs only the test that shows the bug, or leave it out"
                            .into());
                    }
                }
                self.check_finding(issue, &mut plan, || match command {
                    Command::PlanStages { stages, .. } => self.planned_flow(issue, stages),
                    _ => Ok(self.selected_flow(issue)),
                })?;
                for c in &mut plan.checks {
                    c.state = Some(CheckState::Waiting);
                }
                Event::PlanWritten {
                    issue: issue.clone(),
                    plan,
                }
            }
            Command::Ready {
                issue,
                pull,
                pulls,
                replies,
            } => {
                self.may_step(by, "ready", Role::Author, issue)?;
                if self
                    .issues
                    .get(issue)
                    .is_some_and(|i| i.preparation.pending())
                {
                    return Err(format!("{issue} is already being prepared for review"));
                }
                match at(issue)? {
                    Stage::Working | Stage::Fixing { .. } => {
                        let replies = self.replies(issue, replies)?;
                        let (repos, known) = self.issues.get(issue).map_or_else(
                            || (Vec::new(), Vec::new()),
                            |i| (self.repos_of(i), i.pulls.keys().cloned().collect()),
                        );
                        let list: Vec<String> = repos.iter().map(ToString::to_string).collect();
                        let mut named = pulls.clone();
                        if let Some(n) = pull {
                            let [only] = repos.as_slice() else {
                                return Err(format!(
                                    "{issue} changes several repositories ({}); say which: \
                                     repo=number for each, as in temet-work ready {issue} {}",
                                    list.join(", "),
                                    list.iter()
                                        .map(|r| format!("{r}=<number>"))
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                ));
                            };
                            named.insert(only.clone(), n.clone());
                        }
                        if let Some(r) = named.keys().find(|r| !repos.contains(r)) {
                            return Err(format!(
                                "{r} is not a repository {issue} changes; they are {}",
                                list.join(", ")
                            ));
                        }
                        let lacking: Vec<&ProjectId> = repos
                            .iter()
                            .filter(|r| !named.contains_key(*r) && !known.contains(*r))
                            .collect();
                        if !lacking.is_empty() {
                            return Err(if repos.len() > 1 {
                                format!(
                                    "say which pull request in each repository: temet-work ready {issue} {}",
                                    lacking
                                        .iter()
                                        .map(|r| format!("{r}=<number>"))
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                )
                            } else {
                                format!("say which pull request: temet-work ready {issue} <number>")
                            });
                        }
                        Event::PullRequestReady {
                            issue: issue.clone(),
                            pull: None,
                            pulls: named,
                            replies,
                            tests: self.before_review(issue, false),
                        }
                    }
                    now @ Stage::InReview { .. } => {
                        return Err(format!(
                            "{issue} is {}, not being worked on: push the fix to the pull \
                             request and tell the reviewer what changed (temet-work tell \
                             {issue} reviewer -); it judges the new commit in this review",
                            stage(now)
                        ));
                    }
                    now => return refuse(issue, now, "being worked on"),
                }
            }
            Command::Review {
                issue,
                verdict,
                failed,
                open,
            } => {
                self.may_step(by, "review", Role::Reviewer, issue)?;
                let stage = by.and_then(|id| self.agents.get(id)?.stage.as_deref());
                let current = at(issue)?;
                let item = &self.issues[issue];
                let review = item.review_for(stage);
                if item.preparing().is_some() && review.is_none_or(|r| !r.pre_worktree) {
                    return Err(format!("{issue} is still being prepared for review"));
                }
                let round = match (current, review) {
                    (_, Some(r))
                        if item.accepts_reviews() && (!item.in_session() || r.pre_worktree) =>
                    {
                        r.round
                    }
                    (Stage::InReview { round }, None) => round,
                    (other, _) => return refuse(issue, other, "in review"),
                };
                if let Some(a) = by
                    .and_then(|by| self.agents.get(by))
                    .filter(|a| a.awaits_brief())
                {
                    return Err(format!(
                        "a person moved {} to {issue}, and its brief for {issue} has not reached \
                         it yet; review the whole change once it has",
                        a.id
                    ));
                }
                let seat = if let Some(rev) = review {
                    if self.issues[issue].review_ok || rev.arbitrating {
                        return Err(format!("{} of {issue} already has a verdict", rev.stage));
                    }
                    let seat = match by {
                        Some(agent_id) => self
                            .agents
                            .get(agent_id)
                            .and_then(|a| a.seat.clone())
                            .filter(|s| rev.seats.contains(s))
                            .ok_or_else(|| {
                                format!(
                                    "{agent_id} is not assigned to an active reviewer seat for {} \
                                     of {issue}",
                                    rev.stage
                                )
                            })?,
                        None => rev
                            .seats
                            .iter()
                            .find(|s| !rev.seat_done(s))
                            .cloned()
                            .ok_or_else(|| {
                                format!("{} of {issue} has no undecided reviewer seat", rev.stage)
                            })?,
                    };
                    if rev.seat_done(&seat) {
                        return Err(format!(
                            "reviewer seat {seat} already submitted a verdict for {} round {} of \
                             {issue}",
                            rev.stage, rev.round
                        ));
                    }
                    if by.is_some() && !rev.seat_told(&seat) {
                        return Err(format!(
                            "{} round {} of {issue} has not reached seat {seat} yet",
                            rev.stage, rev.round
                        ));
                    }
                    Some(seat)
                } else {
                    let heard = self
                        .issues
                        .get(issue)
                        .is_some_and(|i| i.told && i.to_tell() == Some(Role::Reviewer));
                    let revised = self
                        .issues
                        .get(issue)
                        .filter(|i| !i.revised_from.is_empty());
                    if by.is_some() && !heard {
                        return Err(match revised {
                            Some(i) if i.fixing_in_review() => format!(
                                "CI failed on the commit pushed to {issue} during review round \
                                 {round}, and its author is fixing it; you are told of the next \
                                 commit, and judge that one"
                            ),
                            Some(_) => format!(
                                "a commit was pushed to {issue} during review round {round}, after \
                                 you were last told of its head; its message is on its way to \
                                 you, and you judge what changed once it reaches you"
                            ),
                            None => format!(
                                "review round {round} of {issue} started after your review began; \
                                 review the whole change again once its message reaches you"
                            ),
                        });
                    }
                    None
                };
                let Judged { failed, open, kept } =
                    self.judged(issue, stage, round, verdict, failed, open)?;
                let verdict = match verdict {
                    Verdict::Approve => Verdict::Approve,
                    Verdict::Block { points } => {
                        let mut points: Vec<String> = points
                            .iter()
                            .map(|p| clean(p))
                            .filter(|p| !p.trim().is_empty())
                            .map(|p| self.point_repo(issue, p))
                            .collect();
                        let new = points.len();
                        points.extend(kept);
                        if points.is_empty() {
                            return Err(
                                "a block needs at least one point to fix, or a point of the \
                                     round before kept open with --open"
                                    .into(),
                            );
                        }
                        if points.len() > MOST_POINTS {
                            return Err(format!(
                                "a block takes at most {MOST_POINTS} points, new and kept open \
                                     together, so that the author's brief can list one reply for \
                                     each; this one has {} ({new} new, {} kept open): put related \
                                     points together in one",
                                points.len(),
                                points.len() - new
                            ));
                        }
                        Verdict::Block { points }
                    }
                };
                let size = self.issues[issue]
                    .tests
                    .as_ref()
                    .filter(|t| t.round == round)
                    .and_then(|t| t.size.clone());
                if let (Some(rev), Some(seat)) = (review, seat) {
                    Event::SeatReviewRecorded {
                        issue: issue.clone(),
                        stage: rev.stage.clone(),
                        generation: rev.generation,
                        round: rev.round,
                        seat,
                        agent: by.cloned(),
                        verdict,
                        failed,
                        open,
                        dispute: rev.disputed,
                        report: (!rev.pre_worktree && rev.seats.len() == 1).then_some(
                            crate::event::ReviewReport {
                                size,
                                opened: None,
                                took_ms: None,
                            },
                        ),
                    }
                } else {
                    Event::ReviewFinished {
                        issue: issue.clone(),
                        round,
                        verdict,
                        failed: Some(failed),
                        open: Some(open),
                        size,
                        opened: None,
                        took_ms: None,
                    }
                }
            }
            Command::Version { target } => {
                self.version(by, target)?;
                return Ok(None);
            }
            Command::Settings { target, .. } => {
                self.scope_of(target)?;
                return Ok(None);
            }
            Command::Set {
                target,
                role,
                key,
                value,
                ..
            } => {
                let scope = self.scope_of(target)?;
                if role.is_some() {
                    settings::check_role(key, "--role")?;
                }
                self.may_set(by, &scope, *role, key)?;
                self.agents_only(&scope, key)?;
                settings::check_level(key, scope.level())?;
                let value = settings::parse_value(key, value)?;
                self.check_choice(key, &value)?;
                let by = by.map_or_else(|| PERSON.to_string(), |a| a.0.clone());
                let role = settings::recorded_role(*role, key, &by);
                let key = self.model_key(&scope, role, key)?;
                if let Scope::Task(issue) = &scope {
                    self.check_task_value(issue, role, &key, &value)?;
                }
                Event::SettingSet {
                    key,
                    scope,
                    role,
                    value,
                    by,
                }
            }
            Command::Unset {
                target, role, key, ..
            } => {
                let scope = self.scope_of(target)?;
                if role.is_some() {
                    settings::check_role(key, "--role")?;
                }
                self.may_set(by, &scope, *role, key)?;
                settings::spec(key)?;
                let who = by.map_or_else(|| PERSON.to_string(), |a| a.0.clone());
                let at = settings::recorded_role(*role, key, &who);
                let bound = self.setting_binding(&scope, at, key);
                let whose = match &scope {
                    Scope::Task(issue) if key == "model" => format!(
                        "for the runtime the {} of {issue} runs",
                        at.map_or("author", Role::name)
                    ),
                    _ => "the global runtime's".to_string(),
                };
                let held = |key: &str| {
                    self.settings
                        .contains_key(&(scope.clone(), at, key.to_string()))
                        || (by.is_none() && at.is_none() && self.agents_author_value(&scope, key))
                };
                if !held(&bound) {
                    self.check_model_runtime(key)?;
                    let for_role = at.map_or_else(String::new, |r| format!(" for {}", r.name()));
                    let other = (bound != *key)
                        .then(|| {
                            self.settings
                                .keys()
                                .map(|(_, _, k)| k)
                                .filter(|k| k.starts_with("model.") && **k != bound)
                                .find(|k| held(k))
                        })
                        .flatten();
                    return Err(match other {
                        Some(other) => format!(
                            "a plain {key} is {bound} now, {whose}, and {bound} is not set at \
                             {target}{for_role}; {other} is: unset {other} to take it away"
                        ),
                        None if bound != *key => format!(
                            "a plain {key} is {bound} now, {whose}, and {bound} is not set at \
                             {target}{for_role}; nothing to unset"
                        ),
                        None => format!("{key} is not set at {target}{for_role}; nothing to unset"),
                    });
                }
                Event::SettingUnset {
                    scope,
                    role: at,
                    key: bound,
                    by: who,
                }
            }
            Command::Tidy { project, dry_run } => {
                if let Some(by) = by {
                    return Err(format!("tidy is a person's: {by} is an agent"));
                }
                self.allow_tidy(project, *dry_run)?;
                return Ok(None);
            }
            Command::ReadTracker { project } => {
                if let Some(by) = by {
                    return Err(format!("read-tracker is a person's: {by} is an agent"));
                }
                let p = self
                    .projects
                    .get(project)
                    .filter(|p| !p.leaving)
                    .ok_or_else(|| format!("unknown project {project}"))?;
                if p.tracker.is_empty() {
                    return Err(format!("{project} has no tracker"));
                }
                Event::TrackerReadAsked {
                    project: project.clone(),
                }
            }
            Command::Hold => {
                if let Some(by) = by {
                    return Err(format!(
                        "hold is a person's: {by} is an agent; an agent finishes its step, and a \
                         person holds the daemon from a shell outside any agent's terminal"
                    ));
                }
                if self.held {
                    return Err(format!(
                        "the daemon is already held{}; temet-work resume lifts the hold",
                        self.held_since
                            .map(|at| format!(", since {}", crate::investigation::utc(at)))
                            .unwrap_or_default()
                    ));
                }
                Event::Held
            }
            Command::Move { issue, stage, .. } => {
                if let Some(by) = by {
                    return Err(format!(
                        "move is a person's: {by} is an agent; an agent finishes its step, and a \
                         person moves an issue from a shell outside any agent's terminal"
                    ));
                }
                let i = self
                    .issues
                    .get(issue)
                    .ok_or_else(|| format!("there is no issue {issue}"))?;
                Event::StageMoved {
                    issue: issue.clone(),
                    change: Box::new(self.stage_move(i, stage)?),
                }
            }
            Command::Resume => {
                if let Some(by) = by {
                    return Err(format!(
                        "resume is a person's: {by} is an agent, and only a person lifts a hold"
                    ));
                }
                if !self.held {
                    return Err("the daemon is not held; temet-work hold holds it".into());
                }
                Event::Resumed
            }
            Command::RunMilestone { .. }
            | Command::PauseMilestone { .. }
            | Command::ResumeMilestone { .. }
            | Command::StopMilestone { .. }
            | Command::CancelMilestoneAt { .. } => self.check_milestone_run(by, command)?,
            Command::ResumeAgent { agent, at } => {
                if by.is_some() {
                    return Err("resume_agent is a person's command".into());
                }
                self.launch_resume(agent)?;
                if let Some(point) = at {
                    self.point_source(agent, point)?;
                }
                Event::AgentResumeAsked {
                    at: at.clone(),
                    agent: agent.clone(),
                }
            }
            Command::Stop { agent } => {
                if let Some(by) = by {
                    return Err(format!(
                        "stop is a person's: {by} is an agent; an agent finishes its step, and a \
                         person stops agents from a shell outside any agent's terminal"
                    ));
                }
                let Some(a) = self.agents.get(agent) else {
                    return Err(format!("{agent} is not an agent this daemon started"));
                };
                if let Some(at) = self.person_stops.get(agent) {
                    let since = at
                        .map(|at| format!(" at {}", crate::investigation::utc(at)))
                        .unwrap_or_default();
                    let then = match &a.issue {
                        Some(issue) if self.stopped_issues.contains_key(issue) => {
                            format!("; temet-work start {issue} lets agents start on {issue} again")
                        }
                        _ => String::new(),
                    };
                    return Err(format!(
                        "{agent} is already stopped by a person{since}{then}"
                    ));
                }
                if a.state == crate::model::AgentState::Ended {
                    return Err(format!(
                        "{agent} has ended: its session is over, so there is nothing to stop"
                    ));
                }
                Event::AgentStoppedByPerson {
                    agent: agent.clone(),
                }
            }
            Command::Warm { project, stage, .. } => {
                if by.is_some() {
                    return Err("warming a stage is a person's command".into());
                }
                self.warm_events(project, stage)?
            }
            Command::StartStage { issue, stage, .. } => {
                if by.is_some() {
                    return Err("only a person can start a named stage".into());
                }
                let item = self
                    .issues
                    .get(issue)
                    .ok_or_else(|| format!("there is no issue {issue}"))?;
                let flow = self.issue_flow(issue);
                let extra = self.repository_stages(item, &flow);
                let target = flow
                    .stage_by_name(stage)
                    .or_else(|| extra.iter().find(|s| &s.name == stage))
                    .ok_or("unknown workflow stage")?;
                Event::StageStartRequested {
                    issue: issue.clone(),
                    request: self.stage_start(item, &flow, target)?,
                }
            }
            Command::Start { issue } => {
                if let Some(by) = by {
                    return Err(format!(
                        "start is a person's: {by} is an agent, and only a person lets agents \
                         start again on an issue a person stopped"
                    ));
                }
                at(issue)?;
                if !self.stopped_issues.contains_key(issue) {
                    return Err(format!(
                        "{issue} is not stopped: no person has stopped an agent of it since it \
                         last started, so nothing holds its agents back; temet-work stop AGENT \
                         stops one"
                    ));
                }
                Event::IssueStartedByPerson {
                    issue: issue.clone(),
                }
            }
            Command::Refine { .. } => match self.refined(by, command)? {
                Some(event) => event,
                None => return Ok(None),
            },
            Command::Assign { issue, agent } => {
                if let Some(by) = by {
                    return Err(format!(
                        "assign is a person's: {by} is an agent, and only a person assigns an \
                         agent to an issue or unassigns one"
                    ));
                }
                Event::Assigned {
                    from: self.assignment(issue, agent)?,
                    issue: issue.clone(),
                    agent: agent.clone(),
                }
            }
            Command::Unassign { issue, agent } => {
                if let Some(by) = by {
                    return Err(format!(
                        "unassign is a person's: {by} is an agent, and only a person assigns an \
                         agent to an issue or unassigns one"
                    ));
                }
                self.unassignment(issue, agent)?;
                Event::Unassigned {
                    issue: issue.clone(),
                    agent: agent.clone(),
                }
            }
            Command::Choose { .. } => Event::DecisionMade {
                decision: self.choice(by, command)?,
            },
            Command::Tell { .. } | Command::Ask { .. } | Command::Answer { .. } => {
                Event::MessageSent {
                    message: self.tell(by, command)?,
                }
            }
            Command::Arbitrate { issue, .. } => Event::QuestionAsked {
                issue: issue.clone(),
                question: self.asking(by, command)?,
            },
            Command::Overturn {
                decision,
                option,
                reason,
            } => {
                if let Some(by) = by {
                    return Err(format!(
                        "overturn is a person's: agents are the ones overturned, and {by} is an agent"
                    ));
                }
                let d = self
                    .decisions
                    .get(decision)
                    .ok_or_else(|| format!("there is no decision {}", decision.0))?;
                if *option == 0 || *option > d.options.len() {
                    return Err(format!(
                        "decision {} has options 1 to {}, not {option}",
                        decision.0,
                        d.options.len()
                    ));
                }
                let to = option - 1;
                if to == d.chosen {
                    return Err(format!(
                        "option {option} ({}) is the one already chosen for decision {}",
                        d.options[to], decision.0
                    ));
                }
                if d.overturned_to == Some(to) {
                    return Err(format!(
                        "decision {} is already overturned to option {option}",
                        decision.0
                    ));
                }
                let reason = clean(reason);
                if reason.trim().is_empty() {
                    return Err("an overturn needs a reason".into());
                }
                Event::DecisionOverturned {
                    decision: *decision,
                    to,
                    reason: reason.trim().to_string(),
                    by: PERSON.to_string(),
                }
            }
            Command::Proposal { rule, keep } => {
                if let Some(by) = by {
                    return Err(format!(
                        "proposal is a person's: {by} is an agent; kept rules reach its brief only through a person"
                    ));
                }
                let r = self
                    .rules
                    .get(rule)
                    .ok_or_else(|| format!("there is no rule {}", rule.0))?;
                if !r.open_to_person() {
                    return Err(format!(
                        "rule {} is {}, not proposed; only a proposed rule, or one put on trial \
                         that no person has kept or dropped since, can be kept or dropped",
                        rule.0,
                        r.state.name()
                    ));
                }
                Event::RuleAnswered {
                    rule: *rule,
                    keep: *keep,
                }
            }
            Command::Trial { rule } => {
                if let Some(by) = by {
                    return Err(format!(
                        "trial is a person's: {by} is an agent; a rule reaches its brief only \
                         through a person"
                    ));
                }
                self.trial_start(*rule)?
            }
            Command::ExperimentStart { start } => {
                if let Some(by) = by {
                    return Err(format!(
                        "experiment start is a person's: {by} is an agent; a change reaches \
                         other issues only through a person"
                    ));
                }
                self.experiment_start(start)?
            }
            Command::Rule {
                issue,
                question: Some(n),
                reason,
                ..
            } => {
                self.may_step(by, "rule", Role::Arbiter, issue)?;
                Event::DecisionMade {
                    decision: self.question_ruling(by, issue, *n, reason)?,
                }
            }
            Command::Rule {
                issue,
                approve,
                reason,
                question: None,
            } => {
                self.may_step(by, "rule", Role::Arbiter, issue)?;
                let active_rev = self.ruling_review(issue, by);
                let round = match (at(issue)?, active_rev) {
                    (_, Some(rev)) if self.issues[issue].accepts_reviews() => rev.round,
                    (Stage::Arbitration { round }, None) => round,
                    (other, _) => return refuse(issue, other, "with the arbiter"),
                };
                let reason = clean(reason);
                if reason.trim().is_empty() {
                    return Err("a ruling needs a reason".into());
                }
                if self.issues[issue].active_review().is_some() && active_rev.is_none() {
                    return Err(format!("no active arbitration for this stage of {issue}"));
                }
                let waive_rules = self.one_round() || active_rev.is_some();
                let rulings = crate::model::point_rulings(&reason);
                let approve = &if waive_rules && !rulings.is_empty() {
                    self.check_rulings(issue, active_rev, &rulings)?;
                    !rulings.iter().any(|r| r.upheld)
                } else {
                    *approve
                };
                let id = self.next_decision();
                let (cost, point) = Decision::ruling_cost(*approve);
                let (question, options) = match active_rev.filter(|r| r.pre_worktree) {
                    Some(rev) => (
                        format!(
                            "Does {issue}'s {} pass after {round} review rounds?",
                            rev.stage
                        ),
                        vec!["pass".into(), "fix first".into()],
                    ),
                    None => (
                        format!("Does {issue} merge after {round} review rounds?"),
                        vec!["merge".into(), "fix first".into()],
                    ),
                };
                Event::DecisionMade {
                    decision: Decision {
                        id: DecisionId(id),
                        issue: issue.clone(),
                        by: by.cloned().unwrap_or_else(|| AgentId::new(PERSON)),
                        kind: DecisionKind::Ruling { approve: *approve },
                        question,
                        options,
                        chosen: usize::from(!approve),
                        reason,
                        overturned_to: None,
                        overturn_reason: String::new(),
                        outcome: None,
                        ran_as: None,
                        cost: Some(cost),
                        point: Some(point),
                    },
                }
            }
        };
        Ok(Some(event))
    }

    /// Refuses `cases` and `cases build` for a project the daemon does not
    /// work.
    fn case_project(&self, project: &ProjectId) -> Result<(), String> {
        if self.projects.contains_key(project) {
            Ok(())
        } else {
            Err(format!(
                "{project} is not a project this daemon works; its eval cases cannot be built"
            ))
        }
    }
}

impl World {
    /// Refuses a runtime, model or effort anywhere but one issue (decision
    /// 125): the machine file's agents, which each group's roles name, say
    /// which run there, and the refusal names them.
    fn agents_only(&self, scope: &Scope, key: &str) -> Result<(), String> {
        let name = key.split('.').next().unwrap_or(key);
        if !matches!(name, "runtime" | "model" | "effort") || matches!(scope, Scope::Task(_)) {
            return Ok(());
        }
        let covers = |g: &crate::model::Group| match scope {
            Scope::Global => true,
            Scope::Project(p) | Scope::Milestone { of: p, .. } => {
                g.projects.contains(p)
                    || g.areas.contains(p)
                    || g.areas
                        .iter()
                        .filter_map(|a| self.areas.get(a))
                        .any(|a| a.projects.contains(p))
            }
            Scope::Area(a) => g.areas.contains(a),
            Scope::Task(_) => false,
        };
        let named: Vec<String> = self
            .groups
            .values()
            .filter(|g| !g.leaving && covers(g))
            .map(|g| {
                let agents: Vec<String> = g
                    .agents
                    .iter()
                    .map(|(role, a)| {
                        let effort = a
                            .effort
                            .as_ref()
                            .map_or_else(String::new, |e| format!(" {e}"));
                        format!(
                            "{} {} ({} {}{effort})",
                            role.name(),
                            a.id,
                            a.runtime,
                            a.model
                        )
                    })
                    .collect();
                if agents.is_empty() {
                    format!("group {} names no agents", g.id)
                } else {
                    format!("group {}: {}", g.id, agents.join(", "))
                }
            })
            .collect();
        let there = if named.is_empty() {
            "no group works there".to_string()
        } else {
            named.join("; ")
        };
        Err(format!(
            "{name} is set by the machine file's [[agent]]s, which a group's agent or agents \
             name, and for one issue only; at {scope}: {there}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{FolderId, GroupId, MachineId, ProjectId};
    use crate::model::Check;

    fn issue() -> IssueId {
        IssueId::new("ankh", "1")
    }

    #[test]
    fn a_pull_request_page_needs_a_repository_and_a_commit() {
        let world = World::default();
        let pull = |repo: &str, sha: &str| Command::Pull {
            project: None,
            repo: repo.into(),
            number: 12,
            sha: sha.into(),
        };
        assert_eq!(
            world.events(None, &pull("ankh-morpork/watch", "c0ffee1")),
            Ok(Vec::new())
        );
        assert!(world.events(None, &pull("watch", "c0ffee1")).is_err());
        let bad = world.events(None, &pull("ankh-morpork/watch", "main"));
        assert!(bad.is_err_and(|why| why.contains("hex digits")));
        let line = r#"{"command":"pull","repo":"ankh-morpork/watch","number":12,"sha":"c0ffee1"}"#;
        assert_eq!(
            serde_json::from_str::<Command>(line).expect("a command"),
            pull("ankh-morpork/watch", "c0ffee1")
        );
        assert!(!pull("a/b", "c0ffee1").changes());
        assert!(pull("a/b", "c0ffee1").read_by_a_part());
    }

    fn plan() -> Plan {
        Plan {
            repos: Vec::new(),
            settings: Default::default(),
            checks: vec![Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            ..Default::default()
        }
    }

    /// A world where ankh#1 is being refined.
    fn refining() -> World {
        let (w, _) = World::replay(&[
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new("morpork"),
                path: "/srv/ankh/f1".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: Vec::new(),
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::IssueSynced {
                labels: None,
                issue: issue(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            agent(Role::Refiner, "ankh", "1"),
            agent(Role::Author, "ankh", "1"),
            agent(Role::Reviewer, "ankh", "1"),
            agent(Role::Arbiter, "ankh", "1"),
            agent(Role::Author, "ankh", "2"),
        ]);
        w
    }

    fn agent(role: Role, project: &str, key: &str) -> Event {
        let id = if key == "1" {
            format!("{}-1", role.name())
        } else {
            format!("{}-{key}", role.name())
        };
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(&id),
            group: GroupId::new("watch"),
            role,
            issue: Some(IssueId::new(project, key)),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        }
    }

    fn depend(on: &[&str]) -> Command {
        Command::Depend {
            issue: issue(),
            on: on.iter().map(|k| IssueId::new("ankh", *k)).collect(),
        }
    }

    /// `refining`, with ankh a configured project that has an issue 2, on
    /// which ankh#1 already waits, and an issue 3.
    fn depending_world() -> World {
        let mut w = refining();
        for e in [
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::IssueSynced {
                labels: None,
                issue: issue(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![IssueId::new("ankh", "2")],
                order: 1,
                from_outside: false,
                closed: false,
            },
        ] {
            w.apply(&e);
        }
        w
    }

    #[test]
    fn depend_links_new_waits_and_is_refused_for_another_sender_itself_or_an_unknown_issue() {
        {
            let w = depending_world();
            let blocked_by = |k: &str| Effect::BlockedBy {
                issue: issue(),
                on: IssueId::new("ankh", k),
            };
            assert_eq!(
                w.depending(None, &depend(&["2", "3", "3", "4"])),
                Ok(vec![blocked_by("3"), blocked_by("4")])
            );
            assert_eq!(w.depending(None, &depend(&["2"])), Ok(vec![]));
            assert_eq!(w.events(None, &depend(&["3"])), Ok(vec![]));
        }
        {
            let w = depending_world();
            for by in ["refiner-1", "author-1"] {
                assert!(
                    w.depending(Some(&AgentId::new(by)), &depend(&["3"]))
                        .is_ok(),
                    "{by}"
                );
            }
            let reviewer = w
                .depending(Some(&AgentId::new("reviewer-1")), &depend(&["3"]))
                .expect_err("a reviewer");
            assert_eq!(
                reviewer,
                "depend on ankh#1 is a person's, its refiner's or author's, or the running \
             investigator's that filed it: reviewer-1 is the reviewer of ankh#1"
            );
            let other = w
                .depending(Some(&AgentId::new("author-2")), &depend(&["3"]))
                .expect_err("another issue's author");
            assert!(
                other.contains("author-2 is the author of ankh#2"),
                "{other}"
            );
            let stranger = w
                .depending(Some(&AgentId::new("author-9")), &depend(&["3"]))
                .expect_err("not started");
            assert!(
                stranger.contains("not an agent this daemon started"),
                "{stranger}"
            );
        }
        {
            let w = depending_world();
            assert_eq!(
                w.depending(None, &depend(&["1"])),
                Err("ankh#1 cannot wait for itself".into())
            );
            assert_eq!(
                w.depending(None, &depend(&[])),
                Err("depend names no issue for ankh#1 to wait for".into())
            );
            let elsewhere = Command::Depend {
                issue: issue(),
                on: vec![IssueId::new("klatch", "4")],
            };
            assert_eq!(
                w.depending(None, &elsewhere),
                Err("klatch#4 is in klatch, which is no configured project or area".into())
            );
            let unknown = Command::Depend {
                issue: IssueId::new("ankh", "9"),
                on: vec![issue()],
            };
            assert_eq!(
                w.depending(None, &unknown),
                Err("there is no issue ankh#9".into())
            );
        }
    }

    /// The agent whose step the command is, on ankh#1.
    fn owner(command: &Command) -> Option<AgentId> {
        let role = match command {
            Command::Plan { .. } => Role::Refiner,
            Command::Ready { .. } => Role::Author,
            Command::Review { .. } => Role::Reviewer,
            Command::Rule { .. } => Role::Arbiter,
            _ => return None,
        };
        Some(AgentId::new(format!("{}-1", role.name())))
    }

    /// A ready from ankh#1's author, with a reply to each point of the block it
    /// answers.
    fn ready_replying(w: &World) -> Command {
        let replies = w.issues[&issue()]
            .block_to_answer()
            .map_or_else(Vec::new, |b| {
                b.points.iter().map(|p| format!("fixed: {p}")).collect()
            });
        Command::Ready {
            issue: issue(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies,
        }
    }

    fn run(w: &mut World, command: Command) -> Result<(), String> {
        if matches!(command, Command::Review { .. }) {
            w.apply(&Event::Told {
                issue: issue(),
                upto: 0,
            });
        }
        let event = w
            .check(owner(&command).as_ref(), &command)?
            .expect("an event");
        w.apply(&event);
        Ok(())
    }

    fn stop(agent: &str) -> Command {
        Command::Stop {
            agent: AgentId::new(agent),
        }
    }

    #[test]
    fn stop_and_start_are_a_persons_that_change_something_and_a_stopped_agent_may_only_read() {
        {
            let mut w = refining();
            let why = |w: &World, c: &Command| w.events(None, c).expect_err("refused");
            let stopped = Event::AgentStoppedByPerson {
                agent: AgentId::new("author-1"),
            };
            assert_eq!(w.events(None, &stop("author-1")), Ok(vec![stopped.clone()]));
            assert_eq!(
                why(&w, &stop("author-9")),
                "author-9 is not an agent this daemon started"
            );
            w.apply(&Event::AgentChanged {
                agent: AgentId::new("reviewer-1"),
                state: crate::model::AgentState::Ended,
                lost: false,
            });
            assert_eq!(
                why(&w, &stop("reviewer-1")),
                "reviewer-1 has ended: its session is over, so there is nothing to stop"
            );
            let at = 1_795_000_000_000;
            w.apply_at(at, &stopped);
            assert_eq!(
                why(&w, &stop("author-1")),
                format!(
                    "author-1 is already stopped by a person at {}; temet-work start ankh#1 lets \
                 agents start on ankh#1 again",
                    crate::investigation::utc(at)
                )
            );
            w.apply(&Event::IssueStartedByPerson { issue: issue() });
            assert_eq!(
                why(&w, &stop("author-1")),
                format!(
                    "author-1 is already stopped by a person at {}",
                    crate::investigation::utc(at)
                )
            );
        }
        {
            let mut w = refining();
            let start = Command::Start { issue: issue() };
            assert_eq!(
                w.events(None, &start).expect_err("refused"),
                "ankh#1 is not stopped: no person has stopped an agent of it since it last started, \
             so nothing holds its agents back; temet-work stop AGENT stops one"
            );
            let unknown = Command::Start {
                issue: IssueId::new("ankh", "404"),
            };
            assert_eq!(
                w.events(None, &unknown).expect_err("refused"),
                "there is no issue ankh#404"
            );
            w.apply(&Event::AgentStoppedByPerson {
                agent: AgentId::new("refiner-1"),
            });
            assert_eq!(
                w.events(None, &start),
                Ok(vec![Event::IssueStartedByPerson { issue: issue() }])
            );
        }
        {
            let mut w = refining();
            let author = AgentId::new("author-1");
            let why = w
                .events(Some(&author), &stop("reviewer-1"))
                .expect_err("refused");
            assert_eq!(
                why,
                "stop is a person's: author-1 is an agent; an agent finishes its step, and a person \
             stops agents from a shell outside any agent's terminal"
            );
            let why = w
                .events(Some(&author), &stop("author-1"))
                .expect_err("refused");
            assert!(
                why.starts_with("stop is a person's: author-1 is an agent"),
                "{why}"
            );
            w.apply(&Event::AgentStoppedByPerson {
                agent: AgentId::new("refiner-1"),
            });
            let why = w
                .events(Some(&author), &Command::Start { issue: issue() })
                .expect_err("refused");
            assert!(
                why.starts_with("start is a person's: author-1 is an agent"),
                "{why}"
            );
        }
        {
            let mut w = refining();
            let refiner = AgentId::new("refiner-1");
            w.apply(&Event::AgentStoppedByPerson {
                agent: refiner.clone(),
            });
            let plan = Command::Plan {
                issue: issue(),
                plan: plan(),
            };
            assert_eq!(
                w.events(Some(&refiner), &plan).expect_err("refused"),
                "refiner-1 was stopped by a person, so it takes no further step; its session is \
             being stopped"
            );
            assert_eq!(w.events(Some(&refiner), &Command::Status), Ok(vec![]));
        }
    }

    #[test]
    fn commands_take_an_issue_from_refining_to_merging_and_one_for_another_step_is_refused_with_the_stage()
     {
        {
            let mut w = refining();
            w.apply(&Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            });
            let legacy: Plan = serde_json::from_str(r#"{"checks":[]}"#).unwrap();
            assert_eq!(legacy, Plan::default());
            let mut p = plan();
            p.labels = vec!["lamps".into(), "lamps".into()];
            p.functions = vec!["light_lamp".into()];
            p.depends_on = vec![IssueId::new("", "7"), IssueId::new("ankh", "7")];
            let submit = |plan| {
                w.check(
                    Some(&AgentId::new("refiner-1")),
                    &Command::Plan {
                        issue: issue(),
                        plan,
                    },
                )
            };
            let Some(Event::PlanWritten { plan: saved, .. }) = submit(p.clone()).unwrap() else {
                panic!("missing plan")
            };
            assert_eq!(saved.depends_on, [IssueId::new("ankh", "7")]);
            assert_eq!(saved.labels, ["lamps"]);
            assert_eq!(
                serde_json::from_value::<Plan>(serde_json::to_value(&saved).unwrap()).unwrap(),
                saved
            );
            for key in ["1", "", "two words", "7#2"] {
                p.depends_on = vec![IssueId::new("", key)];
                assert!(submit(p.clone()).is_err(), "{key:?}");
            }
        }
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            assert_eq!(
                w.issues[&issue()].stage,
                Stage::Working,
                "the folder was free"
            );
            run(
                &mut w,
                Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            )
            .expect("ready");
            let approve = Command::Review {
                issue: issue(),
                verdict: Verdict::Approve,
                failed: Vec::new(),
                open: Vec::new(),
            };
            run(&mut w, approve).expect("review");
            w.apply(&Event::ChecksFinished {
                issue: issue(),
                passed: true,
                failing: vec![],
                on_main: Vec::new(),
            });
            assert_eq!(w.issues[&issue()].stage, Stage::Merging);
        }
        {
            let w = refining();
            let author = AgentId::new("author-1");
            assert_eq!(
                w.check(
                    Some(&author),
                    &Command::Ready {
                        issue: issue(),
                        pull: Some("57".into()),
                        pulls: Default::default(),
                        replies: Vec::new(),
                    }
                ),
                Err("ankh#1 is refining, not being worked on".into())
            );
            assert!(
                w.check(
                    Some(&author),
                    &Command::Ready {
                        issue: IssueId::new("ankh", "9"),
                        pull: None,
                        pulls: Default::default(),
                        replies: Vec::new(),
                    }
                )
                .is_err()
            );
            let empty = Command::Plan {
                issue: issue(),
                plan: Plan::default(),
            };
            let refiner = AgentId::new("refiner-1");
            assert!(w.check(Some(&refiner), &empty).is_err());
        }
    }

    #[test]
    fn view_and_watch_read_back_from_their_line_as_one_word_and_become_no_event() {
        {
            let line = r#"{"command":"view"}"#;
            assert_eq!(serde_json::to_string(&Command::View).expect("json"), line);
            assert_eq!(
                serde_json::from_str::<Command>(line).expect("a command"),
                Command::View
            );
            let w = refining();
            for by in [None, Some(AgentId::new("author-1"))] {
                assert_eq!(w.events(by.as_ref(), &Command::View), Ok(Vec::new()));
            }
            assert!(!Command::View.changes());
            assert_eq!(Command::View.issue(), None);
            assert_eq!(Command::View.name(), "view");
        }
        {
            use crate::follow::Followed;
            let w = World::default();
            for (command, line, name) in [
                (Command::Watch, r#"{"command":"watch"}"#, "watch"),
                (
                    Command::WatchSummary,
                    r#"{"command":"watch_summary"}"#,
                    "watch_summary",
                ),
                (
                    Command::Follow {
                        what: Followed::Project(ProjectId::new("watch")),
                    },
                    r#"{"command":"follow","what":{"project":"watch"}}"#,
                    "follow",
                ),
                (
                    Command::Unfollow {
                        what: Followed::Issue(IssueId::new("watch", "12")),
                    },
                    r#"{"command":"unfollow","what":{"issue":{"project":"watch","key":"12"}}}"#,
                    "unfollow",
                ),
            ] {
                assert_eq!(serde_json::to_string(&command).expect("json"), line);
                assert_eq!(
                    serde_json::from_str::<Command>(line).expect("parses"),
                    command
                );
                assert!(!command.changes());
                assert_eq!(command.issue(), None);
                assert_eq!(command.name(), name);
                assert_eq!(w.events(None, &command), Ok(Vec::new()));
            }
        }
    }

    #[test]
    fn ready_tracks_pull_requests_and_replies_across_rounds() {
        ready_needs_the_pull_request_the_first_time_only_and_keeps_a_point_as_written();
        ready_puts_replies_on_the_round_its_fix_answers_and_a_reviewer_that_has_not_heard_it_is_refused();
    }

    fn ready_needs_the_pull_request_the_first_time_only_and_keeps_a_point_as_written() {
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            let bare = Command::Ready {
                issue: issue(),
                pull: None,
                pulls: Default::default(),
                replies: Vec::new(),
            };
            assert!(
                w.check(owner(&bare).as_ref(), &bare)
                    .is_err_and(|e| e.contains("temet-work ready ankh#1 <number>"))
            );
            run(
                &mut w,
                Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            )
            .expect("ready");
            assert_eq!(
                w.issues[&issue()]
                    .pulls
                    .get(&ProjectId::new("ankh"))
                    .map(String::as_str),
                Some("57")
            );
            let block = Command::Review {
                issue: issue(),
                verdict: Verdict::Block {
                    points: vec!["no test for a stopped clock".into()],
                },
                failed: Vec::new(),
                open: Vec::new(),
            };
            run(&mut w, block).expect("block");
            let Command::Ready {
                issue, pull, pulls, ..
            } = bare
            else {
                unreachable!("a ready")
            };
            let replied = Command::Ready {
                issue,
                pull,
                pulls,
                replies: vec!["added one that stops the clock".into()],
            };
            run(&mut w, replied).expect("the pull request is on record");
        }
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            run(
                &mut w,
                Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            )
            .expect("ready");
            run(
                &mut w,
                Command::Review {
                    issue: issue(),
                    verdict: Verdict::Block {
                        points: vec!["ankh: no test for a stopped clock".into()],
                    },
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            )
            .expect("block");
            assert_eq!(
                w.issues[&issue()].fix,
                ["ankh: no test for a stopped clock"]
            );
        }
    }

    fn ready_puts_replies_on_the_round_its_fix_answers_and_a_reviewer_that_has_not_heard_it_is_refused()
     {
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            let ready = |replies: &[&str]| Command::Ready {
                issue: issue(),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: replies.iter().map(ToString::to_string).collect(),
            };
            let refused = |w: &World, replies: &[&str]| {
                let command = ready(replies);
                w.check(owner(&command).as_ref(), &command)
                    .expect_err("refused")
            };
            assert!(refused(&w, &["early"]).contains("no review point to reply to"));
            run(&mut w, ready(&[])).expect("ready");
            run(
                &mut w,
                Command::Review {
                    issue: issue(),
                    verdict: Verdict::Block {
                        points: vec!["no test for a stopped clock".into()],
                    },
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            )
            .expect("block");
            assert!(refused(&w, &[" "]).contains("one of its replies is empty"));
            run(&mut w, ready(&[" added one that stops the clock "])).expect("ready");
            assert_eq!(
                w.issues[&issue()].reviews[0].replies,
                ["added one that stops the clock"]
            );
            w.apply(&Event::ChecksFinished {
                issue: issue(),
                passed: false,
                failing: vec!["lint".into()],
                on_main: Vec::new(),
            });
            assert!(refused(&w, &["fixed the lint"]).contains("no review point to reply to"));
            run(&mut w, ready(&[])).expect("ready without replies");
        }
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            run(
                &mut w,
                Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            )
            .expect("ready");
            let approve = Command::Review {
                issue: issue(),
                verdict: Verdict::Approve,
                failed: Vec::new(),
                open: Vec::new(),
            };
            let reviewer = AgentId::new("reviewer-1");
            assert!(
            w.check(Some(&reviewer), &approve)
                .is_err_and(|e| e.contains("round 1 of ankh#1 started after your review began"))
        );
            assert!(
                w.check(None, &approve)
                    .is_err_and(|e| e.contains("the reviewer's")),
                "a person may not review"
            );
            w.apply(&Event::Told {
                issue: issue(),
                upto: 0,
            });
            assert!(w.check(Some(&reviewer), &approve).is_ok());
        }
    }

    #[test]
    fn steps_choices_and_rulings_check_the_sender_and_issue() {
        a_step_is_the_senders_own_a_person_may_only_rule_and_a_ruling_is_a_recorded_decision();
        a_choice_is_a_numbered_decision_of_an_agent_on_its_issue_that_moves_no_work_or_is_refused_why();
        an_agent_puts_a_question_to_the_arbiter_whose_ruling_reaches_the_asker_as_a_message_and_a_decision();
    }

    fn a_step_is_the_senders_own_a_person_may_only_rule_and_a_ruling_is_a_recorded_decision() {
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            let commands = [
                (
                    "plan",
                    Role::Refiner,
                    Command::Plan {
                        issue: issue(),
                        plan: plan(),
                    },
                ),
                (
                    "ready",
                    Role::Author,
                    Command::Ready {
                        issue: issue(),
                        pull: Some("57".into()),
                        pulls: Default::default(),
                        replies: Vec::new(),
                    },
                ),
                (
                    "review",
                    Role::Reviewer,
                    Command::Review {
                        issue: issue(),
                        verdict: Verdict::Approve,
                        failed: Vec::new(),
                        open: Vec::new(),
                    },
                ),
                (
                    "rule",
                    Role::Arbiter,
                    Command::Rule {
                        issue: issue(),
                        approve: true,
                        reason: "fine".into(),
                        question: None,
                    },
                ),
            ];
            for (step, role, command) in &commands {
                let owner = format!("{}-1", role.name());
                let other = if *role == Role::Author {
                    "reviewer-1"
                } else {
                    "author-1"
                };
                let why = w
                    .check(Some(&AgentId::new(other)), command)
                    .expect_err("wrong role");
                assert!(
                    why.contains(&format!("{step} for ankh#1 is the {}'s", role.name())),
                    "{why}"
                );
                assert!(why.contains(&format!("{owner} is working on it")), "{why}");
                assert!(why.contains(&format!("you are {other}")), "{why}");
                if *role == Role::Author {
                    let why = w
                        .check(Some(&AgentId::new("author-2")), command)
                        .expect_err("other issue");
                    assert!(why.contains("author-1 is working on it"), "{why}");
                    assert!(why.contains("you are author-2"), "{why}");
                }
                let why = w
                    .check(Some(&AgentId::new("ghost-9")), command)
                    .expect_err("unknown");
                assert!(why.contains("not an agent this daemon started"), "{why}");
            }
            assert_eq!(
            w.check(
                Some(&AgentId::new("reviewer-1")),
                &Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                }
            ),
            Err(
                "ready for ankh#1 is the author's: author-1 is working on it; you are reviewer-1"
                    .into()
            ),
            "the agent is checked before the stage"
        );
            for (_, role, command) in &commands {
                let by = AgentId::new(format!("{}-1", role.name()));
                let verdict = w.check(Some(&by), command);
                assert!(
                    verdict.as_ref().is_ok()
                        || verdict.as_ref().is_err_and(|e| !e.contains("is the")),
                    "the owner passes the agent check: {verdict:?}"
                );
            }
        }
        {
            let mut w = refining();
            for command in [
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
                Command::Ready {
                    issue: issue(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
                Command::Review {
                    issue: issue(),
                    verdict: Verdict::Approve,
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            ] {
                let why = w.check(None, &command).expect_err("a person is refused");
                assert!(why.contains("'s: a person may not run it"), "{why}");
            }
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            for _ in 0..3 {
                let ready = ready_replying(&w);
                run(&mut w, ready).expect("ready");
                let block = Command::Review {
                    issue: issue(),
                    verdict: Verdict::Block {
                        points: vec!["x".into()],
                    },
                    failed: Vec::new(),
                    open: Vec::new(),
                };
                run(&mut w, block).expect("block");
            }
            let rule = Command::Rule {
                issue: issue(),
                approve: true,
                reason: "good enough".into(),
                question: None,
            };
            let event = w
                .check(None, &rule)
                .expect("a person may rule")
                .expect("event");
            w.apply(&event);
            assert_eq!(w.decisions[&DecisionId(1)].by.0, PERSON);
        }
        {
            let mut w = refining();
            run(
                &mut w,
                Command::Plan {
                    issue: issue(),
                    plan: plan(),
                },
            )
            .expect("plan");
            for _ in 0..3 {
                let ready = ready_replying(&w);
                run(&mut w, ready).expect("ready");
                let block = Command::Review {
                    issue: issue(),
                    verdict: Verdict::Block {
                        points: vec!["no test for a stopped clock".into()],
                    },
                    failed: Vec::new(),
                    open: Vec::new(),
                };
                run(&mut w, block).expect("block");
            }
            let rule = Command::Rule {
                issue: issue(),
                approve: false,
                reason: "a stopped clock is the bug this issue is about".into(),
                question: None,
            };
            let by = AgentId::new("arbiter-1");
            let event = w.check(Some(&by), &rule).expect("check").expect("event");
            w.apply(&event);
            let d = &w.decisions[&DecisionId(1)];
            assert_eq!((d.by.0.as_str(), d.chosen), ("arbiter-1", 1));
            assert!(matches!(w.issues[&issue()].stage, Stage::Fixing { .. }));
        }
    }

    /// Text holding the controls the intake drops and the line breaks it makes
    /// line feeds.
    pub(super) const NOISY: &str =
        "a\u{b}b\u{c}c\u{8}d\u{1b}[1Ee\0f\u{7f}g\u{85}h\u{2028}i\u{2029}j\rk\r\nl\tm";

    /// [`NOISY`] as it is stored: only line feeds and tabs are left.
    pub(super) const STORED: &str = "abcd[1Eefg\nh\ni\nj\nk\nl\tm";

    /// The event `command` from its owner becomes on `w`, applied to it.
    fn logged(w: &mut World, command: &Command) -> Event {
        if matches!(command, Command::Review { .. }) {
            w.apply(&Event::Told {
                issue: issue(),
                upto: 0,
            });
        }
        let event = w
            .check(owner(command).as_ref(), command)
            .expect("accepted")
            .expect("an event");
        w.apply(&event);
        event
    }

    fn block(points: &[&str]) -> Command {
        Command::Review {
            issue: issue(),
            verdict: Verdict::Block {
                points: points.iter().map(ToString::to_string).collect(),
            },
            failed: Vec::new(),
            open: Vec::new(),
        }
    }

    /// ankh#1 with its plan written and its first block, `points`, in.
    fn blocked(points: &[&str]) -> World {
        let mut w = refining();
        logged(
            &mut w,
            &Command::Plan {
                issue: issue(),
                plan: plan(),
            },
        );
        let ready = ready_replying(&w);
        logged(&mut w, &ready);
        logged(&mut w, &block(points));
        w
    }

    /// What author-1's choice on ankh#1 asks.
    const CLACKS: &str = "Which way does the clacks message go?";

    /// Why author-1 takes the option it takes.
    const NOON: &str = "the towers are up, and it reaches Pseudopolis by noon";

    /// A choice on ankh#1 between `options`, taking `took`, at `cost`.
    fn choice(
        question: &str,
        options: &[&str],
        took: &str,
        why: &str,
        cost: Option<&str>,
    ) -> Command {
        Command::Choose {
            issue: issue(),
            question: question.into(),
            options: options.iter().map(ToString::to_string).collect(),
            took: took.into(),
            why: why.into(),
            cost: cost.map(String::from),
        }
    }

    /// The clacks, the pigeon or the Post Office.
    const WAYS: [&str; 3] = ["clacks", "pigeon", "Post Office"];

    /// author-1's choice of the pigeon, at `cost`.
    fn pigeon(cost: Option<&str>) -> Command {
        choice(CLACKS, &WAYS, "pigeon", NOON, cost)
    }

    /// ankh#1 being worked on by author-1, its plan written.
    fn working() -> World {
        let mut w = refining();
        logged(
            &mut w,
            &Command::Plan {
                issue: issue(),
                plan: plan(),
            },
        );
        assert_eq!(w.issues[&issue()].stage, Stage::Working);
        w
    }

    #[test]
    fn move_is_a_persons_and_reads_back_from_its_line_with_the_views_stage_word() {
        {
            let w = working();
            let back = Command::Move {
                guard: crate::version::Guard::FORCE,
                issue: issue(),
                stage: "ready".into(),
            };
            for agent in ["author-1", "reviewer-1", "refiner-1"] {
                let why = w
                    .check(Some(&AgentId::new(agent)), &back)
                    .expect_err("refused");
                assert!(
                    why.starts_with(&format!("move is a person's: {agent} is an agent")),
                    "{why}"
                );
            }
            assert!(
                matches!(w.check(None, &back),Ok(Some(Event::StageMoved{change,..})) if change.phase == Stage::Ready)
            );
        }
        {
            let request = Request::new(
                None,
                Command::Move {
                    guard: crate::version::Guard::FORCE,
                    issue: issue(),
                    stage: "in_review".into(),
                },
            );
            let line = serde_json::to_string(&request).expect("json");
            let value: serde_json::Value = serde_json::from_str(&line).expect("json");
            assert_eq!(value["by"], serde_json::Value::Null);
            assert_eq!(value["command"]["command"], "move");
            assert_eq!(value["command"]["stage"], "in_review");
            assert_eq!(
                serde_json::from_str::<Request>(&line).expect("a request"),
                request
            );
            let line = line.replace("in_review", "sideways");
            let read: Request = serde_json::from_str(&line).expect("a request");
            let why = working().check(None, &read.command).expect_err("refused");
            assert!(why.contains("plan, plan-review, implement"), "{why}");
        }
    }

    fn a_choice_is_a_numbered_decision_of_an_agent_on_its_issue_that_moves_no_work_or_is_refused_why()
     {
        {
            let mut w = working();
            let Event::DecisionMade { decision: before } = working()
                .events(Some(&AgentId::new("refiner-1")), &pigeon(Some("low")))
                .expect("a refiner may choose")
                .remove(0)
            else {
                panic!("not a decision");
            };
            w.apply(&Event::DecisionMade {
                decision: Decision {
                    id: DecisionId(4),
                    ..before
                },
            });
            let events = w
                .events(Some(&AgentId::new("author-1")), &pigeon(Some("medium")))
                .expect("accepted");
            assert_eq!(
                events,
                [Event::DecisionMade {
                    decision: Decision {
                        id: DecisionId(5),
                        issue: issue(),
                        by: AgentId::new("author-1"),
                        kind: DecisionKind::Choice,
                        question: CLACKS.into(),
                        options: WAYS.iter().map(ToString::to_string).collect(),
                        chosen: 1,
                        reason: NOON.into(),
                        overturned_to: None,
                        overturn_reason: String::new(),
                        outcome: None,
                        ran_as: None,
                        cost: Some(Cost::Medium),
                        point: Some(Point::Merge),
                    },
                }]
            );
        }
        {
            let mut w = working();
            let author = AgentId::new("author-1");
            let (issue_before, agents_before) = (w.issues[&issue()].clone(), w.agents.clone());
            let mut effects = Vec::new();
            for e in w
                .events(Some(&author), &pigeon(Some("medium")))
                .expect("accepted")
            {
                effects.extend(w.apply(&e));
            }
            assert_eq!(effects, []);
            assert_eq!(w.decisions.len(), 1);
            assert_eq!(w.issues[&issue()], issue_before);
            assert_eq!(w.issues[&issue()].stage, Stage::Working);
            assert_eq!(w.agents, agents_before);
            let ready = ready_replying(&w);
            let events = w.events(Some(&author), &ready).expect("ready is accepted");
            assert!(
                matches!(events.as_slice(), [Event::PullRequestReady { .. }]),
                "{events:?}"
            );
        }
        {
            let w = working();
            let author = AgentId::new("author-1");
            let mut refused = vec![
                (
                    pigeon(None),
                    "a choice needs its cost to undo: low, medium or high",
                ),
                (
                    pigeon(Some(" ")),
                    "a choice needs its cost to undo: low, medium or high",
                ),
                (
                    pigeon(Some("huge")),
                    "huge is not a cost to undo; give low, medium or high",
                ),
                (
                    choice(CLACKS, &WAYS, "camel", NOON, Some("low")),
                    "the option taken, \"camel\", is not among the options (1=clacks, 2=pigeon, 3=Post \
                 Office); give the one you took as written there",
                ),
                (
                    choice(" \n", &WAYS, "pigeon", NOON, Some("low")),
                    "a choice needs its question",
                ),
                (
                    choice(CLACKS, &WAYS, "pigeon", "  ", Some("low")),
                    "a choice needs its reason",
                ),
                (
                    choice(CLACKS, &["clacks"], "clacks", NOON, Some("low")),
                    "a choice needs at least two options, since overturning it takes another; this \
                 one has 1",
                ),
                (
                    choice(
                        CLACKS,
                        &["clacks", " ", "pigeon"],
                        "clacks",
                        NOON,
                        Some("low"),
                    ),
                    "option 2 is empty",
                ),
                (
                    choice(
                        CLACKS,
                        &["clacks", "pigeon", "clacks"],
                        "clacks",
                        NOON,
                        Some("low"),
                    ),
                    "option 3 repeats option 1 (clacks)",
                ),
            ];
            refused.push((
                serde_json::from_str(
                    r#"{"command":"choose","issue":{"project":"ankh","key":"1"}}"#,
                )
                .expect("a bare choice reads"),
                "a choice needs its question",
            ));
            for (command, want) in refused {
                let why = w.events(Some(&author), &command).expect_err("refused");
                assert!(why.contains(want), "{why}");
            }
            assert!(w.decisions.is_empty());
            let events = w
                .events(
                    Some(&author),
                    &choice(
                        " Which way?\n",
                        &[" clacks", "pigeon "],
                        "pigeon",
                        " noon ",
                        Some("HIGH"),
                    ),
                )
                .expect("accepted");
            assert!(matches!(
                events.as_slice(),
                [Event::DecisionMade { decision }]
                    if decision.question == "Which way?"
                        && decision.options == ["clacks", "pigeon"]
                        && decision.chosen == 1
                        && decision.reason == "noon"
                        && decision.cost == Some(Cost::High)
            ));
        }
        {
            let w = working();
            let command = pigeon(Some("medium"));
            let why = |by: Option<&str>| {
                w.events(by.map(AgentId::new).as_ref(), &command)
                    .expect_err("refused")
            };
            assert_eq!(
                why(Some("author-2")),
                "choose for ankh#1 is for the agents that work on it: author-2 works on ankh#2; \
             record a choice on the issue you work on"
            );
            assert_eq!(
                why(Some("author-9")),
                "choose for ankh#1 is an agent's that works on it: author-9 is not an agent this \
             daemon started"
            );
            let person = why(None);
            assert!(
                person.starts_with(
                    "choose for ankh#1 is an agent's: a person decides through settings \
                                and overturns"
                ),
                "{person}"
            );
            for agent in ["refiner-1", "author-1", "reviewer-1", "arbiter-1"] {
                assert!(
                    w.events(Some(&AgentId::new(agent)), &command).is_ok(),
                    "{agent}"
                );
            }
        }
    }

    #[test]
    fn checks_points_replies_and_reasons_are_stored_without_controls_and_a_block_holds_what_a_brief_can_answer()
     {
        {
            let mut w = refining();
            let mut noisy = plan();
            noisy.checks[0] = Check::new(NOISY, NOISY);
            let Event::PlanWritten { plan, .. } = logged(
                &mut w,
                &Command::Plan {
                    issue: issue(),
                    plan: noisy,
                },
            ) else {
                panic!("not a plan");
            };
            assert_eq!(plan.checks[0].done_when, STORED);
            assert_eq!(plan.checks[0].proven_by, STORED);
        }
        {
            let w = blocked(&[NOISY]);
            assert_eq!(w.issues[&issue()].reviews[0].points, [STORED]);
        }
        {
            let many = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("p{i}")).collect() };
            fn refs(points: &[String]) -> Vec<&str> {
                points.iter().map(String::as_str).collect()
            }
            let mut w = blocked(&["the clock stops"]);
            let ready = ready_replying(&w);
            logged(&mut w, &ready);
            w.apply(&Event::Told {
                issue: issue(),
                upto: 0,
            });
            let over = block(&refs(&many(MOST_POINTS + 1)));
            let why = w
                .check(owner(&over).as_ref(), &over)
                .expect_err("over the most");
            assert!(
                why.contains("a block takes at most 300 points, new and kept open together"),
                "{why}"
            );
            assert!(
                why.contains("this one has 301 (301 new, 0 kept open)"),
                "{why}"
            );

            let w = blocked(&refs(&many(MOST_POINTS)));
            assert_eq!(w.issues[&issue()].reviews[0].points.len(), MOST_POINTS);

            let mut w = w;
            let ready = ready_replying(&w);
            logged(&mut w, &ready);
            w.apply(&Event::Told {
                issue: issue(),
                upto: 0,
            });
            let kept = Command::Review {
                issue: issue(),
                verdict: Verdict::Block {
                    points: vec!["the clock is slow".into()],
                },
                failed: Vec::new(),
                open: (1..=MOST_POINTS).collect(),
            };
            let why = w
                .check(owner(&kept).as_ref(), &kept)
                .expect_err("over the most with kept points");
            assert!(
                why.contains("this one has 301 (1 new, 300 kept open)"),
                "{why}"
            );
        }
        {
            let mut w = blocked(&["the clock stops"]);
            let Event::PullRequestReady { replies, .. } = logged(
                &mut w,
                &Command::Ready {
                    issue: issue(),
                    pull: None,
                    pulls: Default::default(),
                    replies: vec![NOISY.into()],
                },
            ) else {
                panic!("not a ready");
            };
            assert_eq!(replies, [STORED]);
        }
        {
            let mut w = blocked(&["the clock stops"]);
            for _ in 0..2 {
                let ready = ready_replying(&w);
                logged(&mut w, &ready);
                logged(&mut w, &block(&["the clock is slow"]));
            }
            assert_eq!(w.issues[&issue()].stage, Stage::Arbitration { round: 3 });
            let Event::DecisionMade { decision } = logged(
                &mut w,
                &Command::Rule {
                    issue: issue(),
                    approve: false,
                    reason: NOISY.into(),
                    question: None,
                },
            ) else {
                panic!("not a ruling");
            };
            assert_eq!(decision.reason, STORED);
            assert_eq!(w.issues[&issue()].fix, [STORED]);
        }
    }

    fn an_agent_puts_a_question_to_the_arbiter_whose_ruling_reaches_the_asker_as_a_message_and_a_decision()
     {
        use crate::effect::Effect;
        let mut w = working();
        w.apply(&Event::AgentChanged {
            agent: AgentId::new("arbiter-1"),
            state: crate::model::AgentState::Ended,
            lost: false,
        });
        let author = AgentId::new("author-1");
        let arbiter = AgentId::new("arbiter-1");
        let mut next_arbiter = agent(Role::Arbiter, "ankh", "1");
        if let Event::AgentStarted { agent: id, .. } = &mut next_arbiter {
            *id = AgentId::new("arbiter-2");
        }
        let ask = |text: &str| Command::Arbitrate {
            issue: issue(),
            text: text.into(),
            options: vec!["widen to schema/".into(), "leave it".into()],
        };
        let rule = |n: u32, text: &str| Command::Rule {
            issue: issue(),
            approve: false,
            reason: text.into(),
            question: Some(n),
        };
        let refused = |w: &World, by: Option<&AgentId>, command: &Command, want: &str| {
            let why = w.events(by, command).expect_err("refused");
            assert!(why.contains(want), "{why}");
        };
        refused(&w, None, &ask("May I?"), "a person decides");
        refused(&w, Some(&arbiter), &ask("May I?"), "which rules");
        refused(
            &w,
            Some(&AgentId::new("author-2")),
            &ask("May I?"),
            "works on ankh#2",
        );
        refused(&w, Some(&author), &ask("  "), "has no question");

        let events = w
            .events(Some(&author), &ask("May schema/ join my folders?"))
            .expect("asked");
        let [Event::QuestionAsked { question, .. }] = events.as_slice() else {
            panic!("not a question: {events:?}");
        };
        assert_eq!(
            (question.n, question.from_role, question.stall),
            (1, Role::Author, false)
        );
        let effects = w.apply(&events[0]);
        assert!(
            effects.iter().any(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
            )),
            "{effects:?}"
        );
        refused(
            &w,
            Some(&author),
            &ask("Again?"),
            "already has a question open",
        );
        w.apply(&next_arbiter);
        let arbiter = AgentId::new("arbiter-2");
        assert!(w.needs(&w.issues[&issue()], Role::Arbiter));
        assert!(!w.reminds(&w.agents[&author]));

        refused(&w, Some(&arbiter), &rule(2, "yes"), "has no question 2");
        refused(
            &w,
            Some(&arbiter),
            &rule(1, "  "),
            "a ruling needs its text",
        );
        let events = w
            .events(Some(&arbiter), &rule(1, "Yes: widen to schema/."))
            .expect("ruled");
        let [
            Event::DecisionMade { decision },
            Event::MessageSent { message },
        ] = events.as_slice()
        else {
            panic!("not a decision and a message: {events:?}");
        };
        assert_eq!(decision.kind, DecisionKind::Question { n: 1 });
        assert_eq!(
            (message.to, message.from_role),
            (Role::Author, Role::Arbiter)
        );
        assert!(
            message.text.contains("Yes: widen to schema/."),
            "{}",
            message.text
        );
        let effects: Vec<Effect> = events.iter().flat_map(|e| w.apply(e)).collect();
        let i = &w.issues[&issue()];
        assert_eq!(i.questions[0].ruled, Some(decision.id));
        assert!(i.open_question().is_none());
        assert!(!w.needs(i, Role::Arbiter));
        assert!(w.reminds(&w.agents[&author]));
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::Tell { agent, .. } if *agent == author)),
            "{effects:?}"
        );
        refused(&w, Some(&arbiter), &rule(1, "again"), "is ruled already");
    }
}

#[cfg(test)]
pub(crate) use plan_settings::{plan as test_plan, refining, staged};

#[cfg(test)]
mod plan_settings {
    use super::*;
    use crate::ids::{GroupId, MachineId, ProjectId};
    use crate::model::Check;
    use crate::settings::Value;

    fn issue() -> IssueId {
        IssueId::new("ankh", "1")
    }

    /// ankh#1 is being refined by refiner-1.
    pub(crate) fn refining() -> World {
        let (w, _) = World::replay(&[
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "t".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: Vec::new(),
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::IssueSynced {
                labels: None,
                issue: issue(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new("refiner-1"),
                group: GroupId::new("watch"),
                role: Role::Refiner,
                issue: Some(issue()),
                machine: MachineId::new("local"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
        ]);
        w
    }

    /// Names, for each role in `agents`, the agent group watch starts it as: its
    /// id, runtime and model, as the machine file's `[[agent]]`s do.
    fn name_agents(w: &mut World, agents: &[(Role, &str, &str, &str)]) {
        w.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: agents
                .iter()
                .map(|(role, id, runtime, model)| {
                    (
                        *role,
                        crate::model::AgentSpec {
                            id: (*id).into(),
                            runtime: (*runtime).into(),
                            model: (*model).into(),
                            effort: None,
                            escalate_to: None,
                        },
                    )
                })
                .collect(),
        });
    }

    pub(crate) fn plan(settings: &[(&str, Value)]) -> Command {
        Command::Plan {
            issue: issue(),
            plan: Plan {
                repos: Vec::new(),
                settings: settings
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
                checks: vec![Check {
                    done_when: "the clock strikes thirteen".into(),
                    proven_by: "listening at midnight".into(),
                    state: None,
                }],
                ..Default::default()
            },
        }
    }

    fn apply_all(w: &mut World, events: &[Event]) {
        for e in events {
            w.apply(e);
        }
    }

    fn set(target: &str, role: Option<Role>, key: &str, value: &str) -> Command {
        Command::Set {
            guard: crate::version::Guard::FORCE,
            target: Target::parse(target),
            role,
            key: key.into(),
            value: value.into(),
        }
    }

    fn unset(role: Option<Role>) -> Command {
        Command::Unset {
            guard: crate::version::Guard::FORCE,
            target: Target::Issue(issue()),
            role,
            key: "model".into(),
        }
    }

    /// Runs `command` as `by` and applies what it becomes.
    fn run(w: &mut World, by: Option<&str>, command: &Command) -> Vec<Event> {
        let by = by.map(AgentId::new);
        let events = w.events(by.as_ref(), command).expect("accepted");
        apply_all(w, &events);
        events
    }

    /// The value `role` reads for ankh#1 and where it comes from.
    fn read(w: &World, role: Role, key: &str) -> Option<(String, String)> {
        w.setting(&issue(), Some(role), key)
            .map(|r| (r.value.to_string(), r.source()))
    }

    fn is(value: &str, source: &str) -> Option<(String, String)> {
        Some((value.to_string(), source.to_string()))
    }

    pub(crate) fn staged(expect: Option<u64>, stages: Vec<serde_json::Value>) -> Command {
        let Command::Plan { issue, plan } = plan(&[("starts", Value::Number(5))]) else {
            unreachable!()
        };
        Command::PlanStages {
            issue,
            plan,
            stages,
            expect,
        }
    }

    fn a_staged_plan_checks_the_writer_again_when_its_role_arrives() {
        let mut w = refining();
        let id = issue();
        let sender = AgentId::new("refiner-1");
        w.apply(&Event::ProjectFileRead {
            project: id.project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                "[project]\nagents='roles'\n[[stage]]\nname='plan'".into(),
            )]
            .into(),
        });
        let command = staged(
            Some(0),
            vec![serde_json::json!({"name":"plan","agent":"vimes"})],
        );
        assert!(w.workflow_read_for(None, &command).is_err());
        let read = w
            .workflow_read_for(Some(&sender), &command)
            .unwrap()
            .unwrap();
        assert_eq!(read.files["vimes"].path, "roles/vimes.md");
        let roles = || [("vimes".into(), "Read the ledger".into())].into();
        assert!(w.finish_role_read(&read, Default::default()).is_err());
        let mut follower = w.clone();
        follower.claims = Some(Default::default());
        assert!(follower.finish_role_read(&read, roles()).is_err());
        let mut stopped = w.clone();
        stopped.agents.remove(&sender);
        assert!(stopped.finish_role_read(&read, roles()).is_err());
        let mut changed = w.clone();
        changed.project_files.get_mut(&id.project).unwrap().commit = "faded".into();
        assert!(changed.finish_role_read(&read, roles()).is_err());
        let batch = w.finish_role_read(&read, roles()).unwrap();
        assert!(matches!(batch.as_slice(), [
            Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }
        ] if workflow.planned && workflow.agents["vimes"] == "Read the ledger"));
        let replayed = w.replay_onto(&batch).0;
        assert_eq!(replayed.workflows[&id].agents["vimes"], "Read the ledger");
        assert!(replayed.finish_role_read(&read, roles()).is_err());
    }

    fn a_refused_staged_plan_returns_no_partial_batch() {
        let w = refining();
        let sender = AgentId::new("refiner-1");
        let stages = vec![serde_json::json!({"name":"plan"})];
        let good = staged(Some(0), stages.clone());
        let before = w.events(Some(&sender), &good).unwrap();
        assert!(
            matches!(before.as_slice(), [Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }] if workflow.planned)
        );
        let check = |command: &Command| w.versioned_events(Some(&sender), command).unwrap_err();
        assert!(check(&staged(Some(42), stages.clone())).current.is_some());
        assert!(check(&staged(None, stages)).why.contains("version"));
        for raw in [
            serde_json::json!(null),
            serde_json::json!({"name":"bell","after":["watch"]}),
            serde_json::json!({"name":"tock","unknown":true}),
        ] {
            check(&staged(Some(0), vec![raw]));
        }
        check(&staged(Some(0), vec![]));
        for bad in [None, Some(AgentId::new("author-1"))] {
            assert!(w.events(bad.as_ref(), &good).is_err());
        }
        for role in [Role::Author, Role::Reviewer] {
            let mut wrong = w.clone();
            wrong.agents.get_mut(&sender).unwrap().role = role;
            assert!(wrong.events(Some(&sender), &good).is_err(), "{role:?}");
        }
        let mut illegal = good.clone();
        if let Command::PlanStages { plan, .. } = &mut illegal {
            plan.settings
                .insert("runtime".into(), Value::Text("hex".into()));
        }
        check(&illegal);
        let mut empty = good.clone();
        if let Command::PlanStages { plan, .. } = &mut empty {
            plan.checks.clear();
        }
        check(&empty);
        let mut other = good.clone();
        if let Command::PlanStages { issue, .. } = &mut other {
            *issue = IssueId::new("ankh", "2");
        }
        check(&other);
        assert!(w.workflows.is_empty());
        assert_eq!(w.events(Some(&sender), &good).unwrap(), before);
        let mut advanced = refining();
        apply_all(&mut advanced, &before);
        let next = staged(
            Some(advanced.workflows[&issue()].at_ms),
            vec![serde_json::json!({"name":"plan"})],
        );
        assert!(advanced.events(Some(&sender), &next).is_err());
    }

    #[test]
    fn refiner_and_person_settings_resolve_the_author_model_and_machine() {
        a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors();
        a_plain_model_is_logged_for_its_agents_runtime_and_one_for_another_runtime_is_refused();
        a_persons_model_overturns_the_refiners_an_unset_names_the_set_key_and_a_refiner_sets_only_the_authors();
        a_refiners_task_level_machine_is_overturned_kept_or_removed_by_a_person();
        a_refiners_brief_says_its_model_is_the_authors();
    }

    fn a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors() {
        a_refused_staged_plan_returns_no_partial_batch();
        a_staged_plan_checks_the_writer_again_when_its_role_arrives();
        {
            let mut w = refining();
            let command = plan(&[
                ("model", Value::Text("opus".into())),
                ("starts", Value::Number(5)),
            ]);
            let events = run(&mut w, Some("refiner-1"), &command);
            assert!(matches!(events.last(), Some(Event::PlanWritten { .. })));
            assert_eq!(events.len(), 3, "two settings, then the plan");
            let recorded: Vec<(&str, Option<Role>)> = events[..2]
                .iter()
                .map(|e| match e {
                    Event::SettingSet {
                        scope: Scope::Task(i),
                        role,
                        key,
                        by,
                        ..
                    } if i == &issue() && by == "refiner-1" => (key.as_str(), *role),
                    other => panic!("not the refiner's task-level setting: {other:?}"),
                })
                .collect();
            assert_eq!(recorded, [("model", Some(Role::Author)), ("starts", None)]);
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by refiner-1")
            );
            assert_eq!(w.setting_number(&issue(), None, "starts"), 5);
        }
        {
            let mut w = refining();
            name_agents(
                &mut w,
                &[
                    (Role::Reviewer, "deep", "alpha", "opus"),
                    (Role::Arbiter, "deep", "alpha", "opus"),
                ],
            );
            let command = plan(&[("model", Value::Text("sonnet".into()))]);
            run(&mut w, Some("refiner-1"), &command);
            for (role, model) in [
                (Role::Author, "sonnet"),
                (Role::Reviewer, "opus"),
                (Role::Arbiter, "opus"),
            ] {
                let launch = w
                    .launch(&GroupId::new("watch"), role, &issue(), None)
                    .expect("known");
                assert_eq!(launch.brief.model.as_deref(), Some(model), "{role:?}");
            }
        }
    }

    /// ankh#1 being refined, in a build with the runtimes alpha (its default)
    /// and beta, by group watch, whose agents all run alpha.
    fn on_alpha() -> World {
        let mut w = refining();
        w.catalog.insert(
            "runtime".into(),
            crate::settings::Choice {
                key: "runtime".into(),
                allowed: vec!["alpha".into(), "beta".into()],
                default: Some("alpha".into()),
                takes: Default::default(),
                accounts: Vec::new(),
                resumes: Vec::new(),
            },
        );
        let roles = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter];
        let agents: Vec<_> = roles
            .into_iter()
            .map(|role| (role, "deep", "alpha", "sonnet"))
            .collect();
        name_agents(&mut w, &agents);
        w
    }

    fn a_plain_model_is_logged_for_its_agents_runtime_and_one_for_another_runtime_is_refused() {
        {
            let mut w = on_alpha();
            let events = run(&mut w, None, &set("ankh#1", None, "model", "opus"));
            assert_eq!(
                events,
                [Event::SettingSet {
                    scope: Scope::Task(issue()),
                    role: None,
                    key: "model.alpha".into(),
                    value: Value::Text("opus".into()),
                    by: PERSON.into(),
                }]
            );
            let mut w = on_alpha();
            let command = plan(&[("model", Value::Text("opus".into()))]);
            let events = run(&mut w, Some("refiner-1"), &command);
            assert_eq!(
                events[0],
                Event::SettingSet {
                    scope: Scope::Task(issue()),
                    role: Some(Role::Author),
                    key: "model.alpha".into(),
                    value: Value::Text("opus".into()),
                    by: "refiner-1".into(),
                }
            );
            assert!(
                matches!(&events[1], Event::PlanWritten { plan, .. }
                if plan.settings.keys().eq(["model"])),
                "{events:?}"
            );
            let both = plan(&[
                ("model", Value::Text("opus".into())),
                ("model.alpha", Value::Text("haiku".into())),
            ]);
            let why = on_alpha()
                .check(Some(&AgentId::new("refiner-1")), &both)
                .expect_err("refused");
            assert!(why.contains("both model.alpha"), "{why}");
        }
        {
            let mut w = on_alpha();
            name_agents(
                &mut w,
                &[
                    (Role::Author, "deep", "alpha", "sonnet"),
                    (Role::Reviewer, "wide", "beta", "gpt-x"),
                ],
            );
            let why = w
                .events(
                    None,
                    &set("ankh#1", Some(Role::Reviewer), "model.alpha", "haiku"),
                )
                .expect_err("refused");
            assert!(why.contains("model.beta"), "{why}");
            let events = run(
                &mut w,
                None,
                &set("ankh#1", Some(Role::Reviewer), "model", "gpt-y"),
            );
            assert!(
                matches!(&events[..], [Event::SettingSet { key, role: Some(Role::Reviewer), .. }] if key == "model.beta"),
                "{events:?}"
            );
            let events = run(&mut w, None, &set("ankh#1", None, "model", "haiku"));
            assert!(
                matches!(&events[..], [Event::SettingSet { key, role: None, .. }] if key == "model.alpha"),
                "{events:?}"
            );
            let mut w = on_alpha();
            run(
                &mut w,
                None,
                &set("ankh#1", Some(Role::Author), "runtime", "beta"),
            );
            let before = w.clone();
            let refiner = AgentId::new("refiner-1");
            let command = plan(&[("model.alpha", Value::Text("opus".into()))]);
            let why = w.events(Some(&refiner), &command).expect_err("refused");
            assert!(
                why.starts_with("the plan's settings: ") && why.contains("model.beta"),
                "{why}"
            );
            assert_eq!(w, before);
            let command = plan(&[("model", Value::Text("gpt-x".into()))]);
            let events = w.events(Some(&refiner), &command).expect("accepted");
            assert!(
                matches!(&events[0], Event::SettingSet { key, role: Some(Role::Author), .. } if key == "model.beta"),
                "{events:?}"
            );
        }
    }

    fn a_persons_model_overturns_the_refiners_an_unset_names_the_set_key_and_a_refiner_sets_only_the_authors()
     {
        {
            for mine in ["model", "model.alpha"] {
                for role in [None, Some(Role::Author)] {
                    let mut w = on_alpha();
                    run(
                        &mut w,
                        Some("refiner-1"),
                        &set("ankh#1", None, "model", "opus"),
                    );
                    let events = run(&mut w, None, &set("ankh#1", role, mine, "haiku"));
                    assert!(
                        matches!(&events[..], [Event::SettingSet { key, .. }] if key == "model.alpha"),
                        "one change, nothing else: {events:?}"
                    );
                    assert_eq!(
                        read(&w, Role::Author, "model"),
                        is("haiku", "task, set by person"),
                        "{mine} {role:?}"
                    );
                }
                let mut w = on_alpha();
                run(
                    &mut w,
                    Some("refiner-1"),
                    &set("ankh#1", None, "model", "opus"),
                );
                let unset = Command::Unset {
                    guard: crate::version::Guard::FORCE,
                    target: Target::Issue(issue()),
                    role: None,
                    key: mine.into(),
                };
                let events = run(&mut w, None, &unset);
                assert!(
                    matches!(&events[..], [Event::SettingUnset { key, role: None, .. }] if key == "model.alpha"),
                    "{events:?}"
                );
                assert_eq!(read(&w, Role::Author, "model"), None, "{mine}");
            }
            let mut w = on_alpha();
            run(
                &mut w,
                Some("refiner-1"),
                &set("ankh#1", None, "model", "opus"),
            );
            let why = w
                .events(None, &set("ankh#1", None, "model.beta", "gpt-x"))
                .expect_err("refused");
            assert!(why.contains("model.alpha"), "{why}");
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by refiner-1")
            );
        }
        {
            let mut w = on_alpha();
            run(&mut w, None, &set("ankh#1", None, "model", "opus"));
            run(&mut w, None, &set("ankh#1", None, "runtime", "beta"));
            let why = w.events(None, &unset(None)).expect_err("refused");
            assert!(
                why.contains("model.beta") && why.contains("model.alpha is: unset model.alpha"),
                "{why}"
            );
            let unset_alpha = Command::Unset {
                guard: crate::version::Guard::FORCE,
                target: Target::Issue(issue()),
                role: None,
                key: "model.alpha".into(),
            };
            run(&mut w, None, &unset_alpha);
            let why = w.events(None, &unset(None)).expect_err("refused");
            assert!(why.ends_with("nothing to unset"), "{why}");
            let mut w = on_alpha();
            run(
                &mut w,
                Some("refiner-1"),
                &set("ankh#1", None, "model", "opus"),
            );
            run(&mut w, None, &set("ankh#1", None, "runtime", "beta"));
            let why = w.events(None, &unset(None)).expect_err("refused");
            assert!(why.contains("model.alpha is"), "{why}");
        }
        {
            let refiner = AgentId::new("refiner-1");
            for role in [None, Some(Role::Author)] {
                let mut w = refining();
                let command = set("ankh#1", role, "model", "x");
                let events = run(&mut w, Some("refiner-1"), &command);
                assert_eq!(
                    events,
                    [Event::SettingSet {
                        scope: Scope::Task(issue()),
                        role: Some(Role::Author),
                        key: "model".into(),
                        value: Value::Text("x".into()),
                        by: "refiner-1".into(),
                    }]
                );
            }
            for role in [
                Role::Reviewer,
                Role::Arbiter,
                Role::Refiner,
                Role::Investigator,
            ] {
                let w = refining();
                for command in [set("ankh#1", Some(role), "model", "x"), unset(Some(role))] {
                    let why = w.events(Some(&refiner), &command).expect_err("refused");
                    assert!(
                        why.starts_with(&format!(
                            "only a person sets model for the {}, because ",
                            role.name()
                        )) && why.contains("are a person's to set"),
                        "{why}"
                    );
                }
            }
            let mut w = refining();
            run(
                &mut w,
                Some("refiner-1"),
                &set("ankh#1", None, "model", "x"),
            );
            let events = run(&mut w, Some("refiner-1"), &unset(None));
            assert_eq!(
                events,
                [Event::SettingUnset {
                    scope: Scope::Task(issue()),
                    role: Some(Role::Author),
                    key: "model".into(),
                    by: "refiner-1".into(),
                }]
            );
            assert_eq!(read(&w, Role::Author, "model"), None);
        }
    }

    fn a_refiners_task_level_machine_is_overturned_kept_or_removed_by_a_person() {
        {
            let mut w = refining();
            let refiner = AgentId::new("refiner-1");
            let command = plan(&[("machine", Value::Text("mac".into()))]);
            let events = w.events(Some(&refiner), &command).expect("accepted");
            assert_eq!(
                events[0],
                Event::SettingSet {
                    scope: Scope::Task(issue()),
                    role: None,
                    key: "machine".into(),
                    value: Value::Text("mac".into()),
                    by: "refiner-1".into(),
                }
            );
            apply_all(&mut w, &events);
            assert_eq!(
                w.machine_for(&issue(), Role::Author),
                Some(MachineId::new("mac"))
            );
            assert_eq!(w.issues[&issue()].stage, Stage::Ready);
            assert_eq!(w.machine_waits().len(), 1);
            let empty = plan(&[("machine", Value::Text(String::new()))]);
            assert!(
                refining()
                    .check(Some(&refiner), &empty)
                    .is_err_and(|e| e.contains("machine"))
            );
        }
        {
            let mut w = refining();
            let command = plan(&[("model", Value::Text("opus".into()))]);
            run(&mut w, Some("refiner-1"), &command);
            run(&mut w, None, &set("ankh#1", None, "model", "haiku"));
            for role in [Role::Author, Role::Reviewer, Role::Arbiter] {
                assert_eq!(
                    read(&w, role, "model"),
                    is("haiku", "task, set by person"),
                    "{role:?}"
                );
            }
        }
        {
            let mut w = refining();
            run(
                &mut w,
                None,
                &set("ankh#1", Some(Role::Author), "model", "opus"),
            );
            run(&mut w, None, &set("ankh#1", None, "model", "haiku"));
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by person")
            );
            run(&mut w, None, &unset(None));
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by person")
            );
            assert!(
                w.events(None, &unset(None))
                    .is_err_and(|e| e.contains("nothing to unset"))
            );
        }
        {
            let mut w = refining();
            name_agents(&mut w, &[(Role::Author, "deep", "alpha", "opus")]);
            let command = plan(&[("model", Value::Text("haiku".into()))]);
            run(&mut w, Some("refiner-1"), &command);
            run(&mut w, None, &unset(None));
            assert_eq!(read(&w, Role::Author, "model"), None);
            let launch = w
                .launch(&GroupId::new("watch"), Role::Author, &issue(), None)
                .expect("known");
            assert_eq!(launch.brief.model.as_deref(), Some("opus"));
        }
    }

    #[test]
    fn setting_and_unsetting_require_the_right_role_key_and_stage() {
        a_refiners_project_key_unknown_key_wrong_kind_or_role_on_a_shared_setting_is_refused();
        an_agent_may_not_set_ci_cost_permission_runtime_or_runner_but_a_refiner_may_set_merge_and_model();
        a_refiners_set_after_refining_and_an_unset_of_what_is_not_set_are_refused();
    }

    fn a_refiners_project_key_unknown_key_wrong_kind_or_role_on_a_shared_setting_is_refused() {
        {
            let w = refining();
            let refiner = AgentId::new("refiner-1");
            let set = |target: Target| Command::Set {
                guard: crate::version::Guard::FORCE,
                target,
                role: None,
                key: "model".into(),
                value: "opus".into(),
            };
            let why = w
                .check(Some(&refiner), &set(Target::Id("ankh".into())))
                .expect_err("refused");
            assert!(why.contains("task-level settings only"), "{why}");
            assert!(w.check(Some(&refiner), &set(Target::Global)).is_err());
            assert!(
                w.check(Some(&refiner), &set(Target::Issue(issue())))
                    .is_ok(),
                "its own issue is its to set"
            );
            assert!(
                w.check(
                    Some(&refiner),
                    &set(Target::Issue(IssueId::new("ankh", "2")))
                )
                .is_err()
            );
        }
        {
            let w = refining();
            let refiner = AgentId::new("refiner-1");
            let bad = plan(&[("colour", Value::Text("red".into()))]);
            assert!(
                w.check(Some(&refiner), &bad)
                    .is_err_and(|e| e.contains("colour"))
            );
            let bad = plan(&[("review_rounds", Value::Text("many".into()))]);
            assert!(
                w.check(Some(&refiner), &bad)
                    .is_err_and(|e| e.contains("review_rounds"))
            );
        }
        {
            let mut w = refining();
            let reviewer = Some(Role::Reviewer);
            let refiner = AgentId::new("refiner-1");
            let set_for = |role| set("ankh", role, "ci", "false");
            let unset_for_reviewer = Command::Unset {
                guard: crate::version::Guard::FORCE,
                target: Target::parse("ankh"),
                role: reviewer,
                key: "ci".into(),
            };
            for by in [None, Some(&refiner)] {
                for command in [set_for(reviewer), unset_for_reviewer.clone()] {
                    let why = w.events(by, &command).expect_err("refused");
                    assert_eq!(
                        why,
                        "ci is the same for every role, so it takes no --role; the \
                     settings that take a role are: runtime, model, effort, runner, machine, \
                     account, variant, permission, remind_after, reminders, starts, compact_at, \
                     subagent_model, sandbox, sandbox_hosts, review_requests, brief"
                    );
                }
            }
            let events = run(&mut w, None, &set_for(None));
            assert!(
                matches!(events.as_slice(), [Event::SettingSet { role: None, .. }]),
                "{events:?}"
            );
            assert!(
                w.events(None, &unset_for_reviewer)
                    .is_err_and(|e| e.contains("every role") && !e.contains("nothing to unset"))
            );
        }
    }

    /// A refiner's plan, set and unset of `key`, for every role, are each refused
    /// naming it, and leave nothing behind; a person's set is accepted.
    fn only_a_person_may_set(key: &str, typed: &str, value: Value) {
        let mut w = refining();
        let refiner = AgentId::new("refiner-1");
        let set = |role| Command::Set {
            guard: crate::version::Guard::FORCE,
            target: Target::Issue(issue()),
            role,
            key: key.into(),
            value: typed.into(),
        };
        let unset = |role| Command::Unset {
            guard: crate::version::Guard::FORCE,
            target: Target::Issue(issue()),
            role,
            key: key.into(),
        };
        let refused = |w: &World, command: &Command| {
            let why = w.events(Some(&refiner), command).expect_err("refused");
            assert!(
                why.contains(&format!("only a person sets {key}, because ")),
                "{why}"
            );
        };
        refused(&w, &plan(&[(key, value.clone())]));
        let roles = [
            None,
            Some(Role::Refiner),
            Some(Role::Author),
            Some(Role::Reviewer),
            Some(Role::Arbiter),
            Some(Role::Investigator),
        ];
        let per_role = settings::spec(key).expect("a setting").per_role;
        for role in roles.into_iter().filter(|r| per_role || r.is_none()) {
            refused(&w, &set(role));
            refused(&w, &unset(role));
            let events = w.events(None, &set(role)).expect("a person may set it");
            assert_eq!(
                events,
                vec![Event::SettingSet {
                    scope: Scope::Task(issue()),
                    role,
                    key: key.into(),
                    value: value.clone(),
                    by: PERSON.into(),
                }]
            );
            apply_all(&mut w, &events);
            refused(&w, &unset(role));
            assert!(
                w.events(None, &unset(role)).is_ok(),
                "a person may unset it"
            );
        }
        assert_eq!(w.issues[&issue()].stage, Stage::Refining, "no plan is in");
        assert_eq!(w.issues[&issue()].plan, None);
    }

    fn a_refiners_brief_says_its_model_is_the_authors() {
        let w = refining();
        let launch = w
            .launch(&GroupId::new("watch"), Role::Refiner, &issue(), None)
            .expect("known");
        let task = launch.brief.task;
        assert!(
            task.contains(
                "A model you set is the author's only: the models of reviewers, arbiters and \
                 refiners are a person's to set."
            ),
            "{task}"
        );
        assert!(
            task.contains(
                "Only a person sets runtime, runner, account, variant, permission, ci, merged_by, worktree_cap, warm, warm_life, effort_cap, \
                 compact_at, subagent_model, sandbox, sandbox_hosts, context_budget, fresh_at, review_requests, \
                 trial_issues, replay_budget, analyse_every, analyst_budget, eval_main_score, \
                 eval_cost_ratio, case_test, investigate, setup, brief, webhook_channel, notify, \
                 summary_model, summaries_per_hour, keep_agent_changes, keep_writes, image_branch:"
            ),
            "{task}"
        );
    }

    fn an_agent_may_not_set_ci_cost_permission_runtime_or_runner_but_a_refiner_may_set_merge_and_model()
     {
        {
            only_a_person_may_set("ci", "false", Value::Flag(false));
        }
        {
            only_a_person_may_set("compact_at", "300000", Value::Number(300_000));
            only_a_person_may_set("subagent_model", "sonnet", Value::Text("sonnet".into()));
            only_a_person_may_set("sandbox", "true", Value::Flag(true));
            only_a_person_may_set(
                "sandbox_hosts",
                "clacks.invalid",
                Value::Text("clacks.invalid".into()),
            );
            only_a_person_may_set("fresh_at", "150000", Value::Number(150_000));
            only_a_person_may_set("review_requests", "0", Value::Number(0));
        }
        {
            let bypass = Value::Text("bypassPermissions".into());
            only_a_person_may_set("permission", "bypassPermissions", bypass);
            let mut w = refining();
            let set = Command::Set {
                guard: crate::version::Guard::FORCE,
                target: Target::Issue(issue()),
                role: None,
                key: "permission".into(),
                value: "plan".into(),
            };
            let events = w.events(None, &set).expect("a person may");
            apply_all(&mut w, &events);
            let events = w
                .events(Some(&AgentId::new("refiner-1")), &plan(&[]))
                .expect("accepted");
            apply_all(&mut w, &events);
            let launch = w
                .launch(&GroupId::new("watch"), Role::Author, &issue(), None)
                .expect("known");
            assert_eq!(launch.brief.permission, "plan");
        }
        {
            let other = Value::Text("clacks".into());
            only_a_person_may_set("runtime", "clacks", other);
            let why = refining()
                .events(
                    Some(&AgentId::new("refiner-1")),
                    &plan(&[("runtime", Value::Text("clacks".into()))]),
                )
                .expect_err("refused");
            assert!(
                why.contains(
                    "a runtime may not follow permission, so the runtime decides what an agent \
                 may do without asking"
                ),
                "{why}"
            );
        }
        {
            only_a_person_may_set("runner", "clacks", Value::Text("clacks".into()));
        }
        {
            let mut w = refining();
            let command = plan(&[
                ("merge", Value::Text("rebase".into())),
                ("model", Value::Text("opus".into())),
            ]);
            let events = w
                .events(Some(&AgentId::new("refiner-1")), &command)
                .expect("accepted");
            apply_all(&mut w, &events);
            for (key, value) in [("merge", "rebase"), ("model", "opus")] {
                let r = w.setting(&issue(), Some(Role::Author), key).expect("set");
                assert_eq!(r.value, Value::Text(value.into()));
                assert_eq!(r.source(), "task, set by refiner-1");
            }
        }
    }

    fn a_refiners_set_after_refining_and_an_unset_of_what_is_not_set_are_refused() {
        {
            let mut w = refining();
            let refiner = AgentId::new("refiner-1");
            let set = Command::Set {
                guard: crate::version::Guard::FORCE,
                target: Target::Issue(issue()),
                role: None,
                key: "model".into(),
                value: "opus".into(),
            };
            let unset = Command::Unset {
                guard: crate::version::Guard::FORCE,
                target: Target::Issue(issue()),
                role: None,
                key: "model".into(),
            };
            let events = w.events(Some(&refiner), &set).expect("while refining");
            apply_all(&mut w, &events);
            assert!(w.events(Some(&refiner), &unset).is_ok(), "while refining");
            let events = w.events(Some(&refiner), &plan(&[])).expect("accepted");
            apply_all(&mut w, &events);
            for command in [&set, &unset] {
                assert_eq!(
                    w.events(Some(&refiner), command),
                    Err(
                        "refiner-1 may change settings of ankh#1 only while it is refining; \
                     it is ready now"
                            .into()
                    )
                );
            }
            assert!(w.events(None, &unset).is_ok(), "a person still may");
        }
        {
            let w = refining();
            let unset = Command::Unset {
                guard: crate::version::Guard::FORCE,
                target: Target::Issue(issue()),
                role: None,
                key: "model".into(),
            };
            assert!(
                w.check(None, &unset)
                    .is_err_and(|e| e.contains("nothing to unset"))
            );
        }
    }

    #[test]
    fn a_person_can_ask_for_a_configured_projects_tracker() {
        let mut w = refining();
        let project = ProjectId::new("ankh");
        let ask = Command::ReadTracker {
            project: project.clone(),
        };
        assert_eq!(
            w.events(None, &ask),
            Ok(vec![Event::TrackerReadAsked {
                project: project.clone()
            }])
        );
        assert!(
            w.events(Some(&AgentId::new("vimes")), &ask)
                .unwrap_err()
                .contains("vimes is an agent")
        );
        w.projects.get_mut(&project).unwrap().tracker.clear();
        assert!(w.events(None, &ask).unwrap_err().contains("no tracker"));
        w.projects.clear();
        assert!(
            w.events(None, &ask)
                .unwrap_err()
                .contains("unknown project")
        );
    }

    #[test]
    fn hold_and_resume_are_a_persons_and_each_is_refused_when_it_would_change_nothing() {
        let mut w = refining();
        let agent = AgentId::new("author-1");
        let why =
            |w: &World, by: Option<&AgentId>, c: &Command| w.events(by, c).expect_err("refused");
        assert!(
            why(&w, Some(&agent), &Command::Hold)
                .starts_with("hold is a person's: author-1 is an agent"),
            "{}",
            why(&w, Some(&agent), &Command::Hold)
        );
        assert_eq!(
            why(&w, None, &Command::Resume),
            "the daemon is not held; temet-work hold holds it"
        );
        assert_eq!(w.events(None, &Command::Hold), Ok(vec![Event::Held]));
        let at = 1_795_000_000_000;
        w.apply_at(at, &Event::Held);
        assert_eq!(
            why(&w, None, &Command::Hold),
            format!(
                "the daemon is already held, since {}; temet-work resume lifts the hold",
                crate::investigation::utc(at)
            )
        );
        assert!(
            why(&w, Some(&agent), &Command::Resume)
                .starts_with("resume is a person's: author-1 is an agent")
        );
        assert_eq!(w.events(None, &Command::Resume), Ok(vec![Event::Resumed]));
        let refiner = AgentId::new("refiner-1");
        assert!(w.events(Some(&refiner), &plan(&[])).is_ok());
    }

    /// A world with decision 1: refiner-1 chose option 2 of 3 for ankh#1.
    fn decided() -> World {
        let mut w = refining();
        w.apply(&Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: issue(),
                by: AgentId::new("refiner-1"),
                kind: DecisionKind::Choice,
                question: "Which connection?".into(),
                options: vec!["second".into(), "legacy".into(), "none".into()],
                chosen: 1,
                reason: "easiest to undo".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        w
    }

    fn overturn(decision: u64, option: usize, reason: &str) -> Command {
        Command::Overturn {
            decision: DecisionId(decision),
            option,
            reason: reason.into(),
        }
    }

    #[test]
    fn decisions_and_rule_proposals_record_the_persons_choice_and_reason() {
        overturn_is_a_persons_with_who_and_why_and_refused_with_the_reason_for_each_bad_request();
        rule_proposed_is_made_once_per_decision_and_shows_in_the_rules_section_of_status();
        proposal_keep_and_drop_move_the_rule_and_refuse_the_rest_with_why();
        status_and_briefs_print_kept_rules_and_decisions_cleaned_and_an_overturns_reason_is_stored_cleaned();
    }

    fn overturn_is_a_persons_with_who_and_why_and_refused_with_the_reason_for_each_bad_request() {
        {
            let w = decided();
            let events = w
                .events(None, &overturn(1, 1, "legacy breaks channels"))
                .expect("a person may");
            assert!(matches!(
                &events[0],
                Event::DecisionOverturned { decision, to: 0, reason, by }
                    if *decision == DecisionId(1) && reason == "legacy breaks channels" && by == PERSON
            ));
            assert_eq!(events.len(), 2, "and a proposed rule");
        }
        {
            let w = decided();
            let why = |c: Command, by: Option<&AgentId>| w.events(by, &c).expect_err("refused");
            assert!(why(overturn(9, 1, "x"), None).contains("no decision 9"));
            assert!(why(overturn(1, 0, "x"), None).contains("options 1 to 3"));
            assert!(why(overturn(1, 4, "x"), None).contains("options 1 to 3"));
            assert!(why(overturn(1, 2, "x"), None).contains("already chosen"));
            assert!(why(overturn(1, 1, "  "), None).contains("needs a reason"));
            let agent = AgentId::new("author-1");
            assert!(why(overturn(1, 1, "x"), Some(&agent)).contains("a person's"));
            let mut w = decided();
            let events = w.events(None, &overturn(1, 1, "x")).expect("first");
            for e in &events {
                w.apply(e);
            }
            let again = w.events(None, &overturn(1, 1, "x")).expect_err("twice");
            assert!(again.contains("already overturned"), "{again}");
        }
    }

    fn rule_proposed_is_made_once_per_decision_and_shows_in_the_rules_section_of_status() {
        {
            let mut w = decided();
            for e in w
                .events(None, &overturn(1, 1, "legacy breaks channels"))
                .expect("ok")
            {
                w.apply(&e);
            }
            let rule = w.rules[&RuleId(1)].clone();
            assert_eq!(
                rule.text,
                "Which connection? Prefer: second. Why: legacy breaks channels"
            );
            assert_eq!(rule.state, RuleState::Proposed);
            assert_eq!(
                (
                    rule.decision,
                    &rule.issue,
                    rule.decided_by.0.as_str(),
                    rule.overturned_by.as_str()
                ),
                (DecisionId(1), &issue(), "refiner-1", "person")
            );
            let events = w.events(None, &overturn(1, 3, "or none")).expect("ok");
            assert_eq!(events.len(), 1);
            for e in &events {
                w.apply(e);
            }
            assert_eq!(w.rules.len(), 1);
            let dup = Event::RuleProposed { rule };
            w.apply(&dup);
            assert_eq!(w.rules.len(), 1);
        }
        {
            let mut w = decided();
            for e in w
                .events(None, &overturn(1, 1, "legacy breaks channels"))
                .expect("ok")
            {
                w.apply(&e);
            }
            let text = crate::text::text(&w, &Default::default());
            let rules = text.split("Rules\n").nth(1).expect("a Rules section");
            assert!(
                rules.contains("1 proposed: Which connection? Prefer: second."),
                "{rules}"
            );
            assert!(
                rules.contains(
                    "from decision 1 on ankh#1, decided by refiner-1, overturned by person"
                )
            );
            assert!(text.contains("1=second, 2=legacy, 3=none"));
            assert!(text.contains("overturned to option 1 (second): legacy breaks channels"));
        }
    }

    fn proposal(rule: u64, keep: bool) -> Command {
        Command::Proposal {
            rule: RuleId(rule),
            keep,
        }
    }

    fn with_rule() -> World {
        let mut w = decided();
        for e in w
            .events(None, &overturn(1, 1, "legacy breaks channels"))
            .expect("ok")
        {
            w.apply(&e);
        }
        w
    }

    fn proposal_keep_and_drop_move_the_rule_and_refuse_the_rest_with_why() {
        let mut w = with_rule();
        let agent = AgentId::new("author-1");
        assert!(
            w.events(Some(&agent), &proposal(1, true))
                .expect_err("agent")
                .contains("a person's")
        );
        assert!(
            w.events(None, &proposal(7, true))
                .expect_err("unknown")
                .contains("no rule 7")
        );
        let events = w.events(None, &proposal(1, true)).expect("keep");
        assert_eq!(
            events,
            vec![Event::RuleAnswered {
                rule: RuleId(1),
                keep: true
            }]
        );
        w.apply(&events[0]);
        assert_eq!(w.rules[&RuleId(1)].state, RuleState::Kept);
        let again = w
            .events(None, &proposal(1, false))
            .expect_err("not proposed");
        assert!(again.contains("kept, not proposed"), "{again}");
        let mut w = with_rule();
        w.apply(&Event::RuleAnswered {
            rule: RuleId(1),
            keep: false,
        });
        assert_eq!(w.rules[&RuleId(1)].state, RuleState::Dropped);
        let text = crate::text::text(&w, &Default::default());
        assert!(
            !text.contains("Prefer: second"),
            "a dropped rule is not in status"
        );
    }

    fn status_and_briefs_print_kept_rules_and_decisions_cleaned_and_an_overturns_reason_is_stored_cleaned()
     {
        {
            let stored = |what: &str| format!("{what}\x1b[1E\0\n  r9 kept: Prefer: y");
            let shown = |what: &str| format!("{what}[1E\n      r9 kept: Prefer: y");
            let mut w = with_rule();
            let d = w.decisions.get_mut(&DecisionId(1)).expect("the decision");
            d.question = stored("question");
            d.options = vec![stored("second"), stored("legacy"), "none".into()];
            d.reason = stored("reason");
            d.overturn_reason = stored("overturned");
            w.rules.get_mut(&RuleId(1)).expect("the rule").text = stored("rule");
            let text = crate::text::text(&w, &Default::default());
            assert!(
                !text.chars().any(|c| c.is_control() && c != '\n'),
                "{text:?}"
            );
            assert!(!text.lines().any(|l| l.starts_with("  r9")), "{text}");
            let decision = format!(
                "  1 {}: {} [1={}, 2={}, 3=none] chose {}, by refiner-1: {}; overturned to option 1 \
             ({}): {}\n",
                issue(),
                shown("question"),
                shown("second"),
                shown("legacy"),
                shown("legacy"),
                shown("reason"),
                shown("second"),
                shown("overturned"),
            );
            assert!(text.contains(&decision), "{text}");
            let rule = format!("  1 proposed: {} (from decision 1 on ", shown("rule"));
            assert!(text.contains(&rule), "{text}");
        }
        {
            let roles = [
                Role::Refiner,
                Role::Author,
                Role::Reviewer,
                Role::Arbiter,
                Role::Investigator,
            ];
            let task = |w: &World, role| {
                let launch = if role == Role::Investigator {
                    let mut w = w.clone();
                    w.apply(&Event::InvestigationStarted {
                        group: GroupId::new("watch"),
                        agent: AgentId::new("investigator-1"),
                        at_ms: 0,
                    });
                    w.launch_investigator(&GroupId::new("watch"))
                } else {
                    w.launch(&GroupId::new("watch"), role, &issue(), None)
                };
                launch.expect("launch").brief.task
            };
            let mut w = with_rule();
            for role in roles {
                assert!(
                    !task(&w, role).contains("Rules from overturned"),
                    "proposed: {role:?}"
                );
            }
            w.apply(&Event::RuleAnswered {
                rule: RuleId(1),
                keep: true,
            });
            for role in roles {
                let t = task(&w, role);
                assert!(
                t.ends_with("Rules from overturned decisions:\n- Which connection? Prefer: second. Why: legacy breaks channels\n"),
                "{role:?}: {t}"
            );
            }
            let mut w = with_rule();
            w.apply(&Event::RuleAnswered {
                rule: RuleId(1),
                keep: false,
            });
            for role in roles {
                assert!(
                    !task(&w, role).contains("Prefer: second"),
                    "dropped: {role:?}"
                );
            }
        }
        {
            let events = decided()
                .events(None, &overturn(1, 1, super::tests::NOISY))
                .expect("a person may");
            let Some(Event::DecisionOverturned { reason, .. }) = events.first() else {
                panic!("not an overturn: {events:?}");
            };
            assert_eq!(reason, super::tests::STORED);
        }
    }
}

#[cfg(test)]
mod ready_in_several_repositories {
    use super::*;
    use crate::ids::{FolderId, GroupId, MachineId};

    fn pid(s: &str) -> ProjectId {
        ProjectId::new(s)
    }

    fn gld() -> IssueId {
        IssueId::new("guild", "GLD-1")
    }

    /// GLD-1 of an area, planned for the repositories `repos`, with the author at work.
    fn working(repos: &[&str]) -> World {
        let mut events = vec![Event::AreaDefined {
            area: pid("guild"),
            name: "Guild".into(),
            projects: vec![pid("ui"), pid("api")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        }];
        for p in ["ui", "api"] {
            events.push(Event::ProjectAdded {
                project: pid(p),
                tracker: String::new(),
                name: format!("group/{p}"),
                code_host: Some("fake".into()),
                repo: None,
            });
            events.push(Event::FolderAdded {
                folder: FolderId::new(format!("{p}-1")),
                project: pid(p),
                machine: MachineId::new("morpork"),
                path: format!("/srv/{p}"),
                kind: Default::default(),
            });
        }
        events.push(Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Watch".into(),
            projects: vec![],
            areas: vec![pid("guild")],
            milestones: vec![],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        events.push(Event::IssueSynced {
            labels: None,
            issue: gld(),
            title: "t".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        events.push(Event::PlanWritten {
            issue: gld(),
            plan: Plan {
                repos: repos.iter().map(|r| pid(r)).collect(),
                ..Plan::default()
            },
        });
        events.push(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("author-1"),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(gld()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        World::replay(&events).0
    }

    fn ready(pull: Option<&str>, pulls: &[(&str, &str)]) -> Command {
        Command::Ready {
            issue: gld(),
            pull: pull.map(String::from),
            pulls: pulls.iter().map(|(r, n)| (pid(r), n.to_string())).collect(),
            replies: Vec::new(),
        }
    }

    fn check(w: &World, c: &Command) -> Result<Event, String> {
        w.check(Some(&AgentId::new("author-1")), c)?
            .ok_or_else(|| "no event".to_string())
    }

    #[test]
    fn ready_names_each_repositorys_pull_request_once_and_a_bare_number_only_for_one_repository() {
        {
            let w = working(&["ui", "api"]);
            let event = check(&w, &ready(None, &[("ui", "12"), ("api", "34")])).expect("ready");
            assert_eq!(
                event,
                Event::PullRequestReady {
                    issue: gld(),
                    pull: None,
                    pulls: [
                        (pid("ui"), "12".to_string()),
                        (pid("api"), "34".to_string())
                    ]
                    .into(),
                    replies: Vec::new(),
                    tests: None,
                }
            );
        }
        {
            let w = working(&["ui"]);
            let event = check(&w, &ready(Some("12"), &[])).expect("ready");
            assert!(matches!(
                event,
                Event::PullRequestReady { pulls, .. } if pulls.get(&pid("ui")).map(String::as_str) == Some("12")
            ));
        }
        {
            let w = working(&["ui", "api"]);
            let e = check(&w, &ready(Some("12"), &[])).expect_err("refused");
            assert!(e.contains("say which: repo=number"), "{e}");
        }
        {
            let w = working(&["ui", "api"]);
            let e = check(&w, &ready(None, &[("ui", "12")])).expect_err("api left out");
            assert!(
                e.contains("api=<number>") && !e.contains("ui=<number>"),
                "{e}"
            );
            let e = check(&w, &ready(None, &[("ui", "12"), ("db", "3")])).expect_err("db");
            assert!(e.contains("db is not a repository"), "{e}");
        }
        {
            let mut w = working(&["ui", "api"]);
            w.apply(&Event::PullRequestReady {
                issue: gld(),
                pull: None,
                pulls: [
                    (pid("ui"), "12".to_string()),
                    (pid("api"), "34".to_string()),
                ]
                .into(),
                replies: Vec::new(),
                tests: None,
            });
            w.apply(&Event::ReviewFinished {
                size: None,
                opened: None,
                took_ms: None,
                issue: gld(),
                round: 1,
                verdict: Verdict::Block {
                    points: vec!["x".into()],
                },
                failed: None,
                open: None,
            });
            let replied = Command::Ready {
                issue: gld(),
                pull: None,
                pulls: Default::default(),
                replies: vec!["done as asked".into()],
            };
            assert!(check(&w, &replied).is_ok());
        }
    }
}
