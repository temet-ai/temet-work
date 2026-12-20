//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

use crate::event::Verdict;
use crate::ids::{
    AgentId, DecisionId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::model::{Plan, Role};
use crate::settings::Target;
use serde::{Deserialize, Serialize};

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
    /// The state as data (`View`), for a front end.
    View,
    /// The state as data, then again each time it changes, on the same
    /// connection: a front end follows it instead of asking for `view` again and
    /// again. Admitted as `view` is.
    Watch,
    /// The state as a summary ([`crate::follow`]), then each change to it: a line per project,
    /// no issue. Answered with a `Reply::Changed`; the connection then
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
        /// sender (`offering::narrowed`) whatever a client sent.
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
        /// admitted sender (`offering::narrowed`) whatever a client sent:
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
        /// The body, JSON of at most `crate::records::RECORD_BYTES`; never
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
    /// their turn (`World::held`).
    Hold,
    /// A person lifts the hold, so work starts again.
    Resume,
    /// A person pauses the automatic work of one project: agents at work finish their turn, and
    /// a stage runs only when a person starts it (`World::project_pauses`).
    PauseProject {
        /// The project or area.
        project: ProjectId,
    },
    /// A person starts the automatic work of one project again.
    StartProject {
        /// The project or area.
        project: ProjectId,
    },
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
    /// stage needs that role now (`World::assignment`).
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

impl crate::flow::Facts {
    /// The body to file for `session`, which the project may require it to name; a body that
    /// lacks what the project asks for is refused.
    pub fn issue_body(&self, body: &str, session: Option<&str>) -> Result<String, String> {
        let attribution = self.check_body(body)?;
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

    /// Checks that `body` has the project's sections, and returns the session it names, if any.
    pub fn check_body<'a>(&self, body: &'a str) -> Result<Option<&'a str>, String> {
        if self.issue_sections.is_empty() && !self.filed_by {
            return Ok(None);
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
        Ok(attribution)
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
            | Self::PauseProject { .. }
            | Self::StartProject { .. }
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

/// Who a decision is recorded as made by when a person makes it.
pub const PERSON: &str = "person";
