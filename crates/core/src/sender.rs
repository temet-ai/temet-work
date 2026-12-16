//! Who sent a request, and whether the daemon takes the sender at its word: an
//! agent by its secret ([`SECRET_VAR`](crate::launch::SECRET_VAR)), of which the log
//! keeps and the core compares only the SHA-256 digest, and a person by [`PERSON_VAR`].

use serde::{Deserialize, Serialize};

use crate::command::Command;
use crate::ids::AgentId;
use crate::launch::PERSON_VAR;
use crate::model::{Agent, AgentState};
use crate::world::World;

/// The SHA-256 digest of an agent's secret, as 64 lowercase hex digits. It can
/// be logged and shown: the secret cannot be had back from it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(pub String);

impl Digest {
    /// The digest from the hash's 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        use std::fmt::Write;
        let mut hex = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(hex, "{b:02x}");
        }
        Self(hex)
    }
}

/// Whether a request proved it came from the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Peer {
    /// The request carried the person token in the daemon's file, or was made
    /// inside the daemon.
    Person,
    /// It did not prove it: it carried no person token, or one the daemon could
    /// not match.
    Unproven {
        /// Why a token it carried could not be matched, naming the file, such as
        /// a file others may read or one that holds another token; none when it
        /// carried no token.
        why: Option<String>,
    },
}

impl Peer {
    /// A request that carried no person token.
    pub const NONE: Self = Self::Unproven { why: None };
}

/// A request's sender, as far as the daemon can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    /// The agent the request names; `None` for a person.
    pub by: Option<AgentId>,
    /// The digest of the secret the request carried.
    pub proof: Option<Digest>,
    /// Whether it proved it came from the person.
    pub peer: Peer,
}

impl World {
    /// The agent this daemon started with the secret whose digest is `digest`.
    fn holder(&self, digest: &Digest) -> Option<&Agent> {
        self.agents
            .values()
            .find(|a| a.secret_digest.as_ref() == Some(digest))
    }

    /// Whether `sender` is a discussion session, by the agent it names or by the one whose
    /// secret it carries, whatever it names.
    pub fn discusses(&self, sender: &Sender) -> bool {
        let named = sender.by.as_ref().and_then(|id| self.agents.get(id));
        let carried = sender.proof.as_ref().and_then(|p| self.holder(p));
        [named, carried]
            .into_iter()
            .flatten()
            .any(|a| a.discussion.is_some())
    }

    /// Why the daemon does not take `sender` at its word for `command`. A request
    /// naming a live agent needs its secret; one naming no agent that changes something
    /// needs the person token ([`Peer::Person`]) and is refused if it carries an agent's secret.
    pub fn admit(&self, sender: &Sender, command: &Command) -> Result<(), String> {
        if let Command::RunNote { run, .. } = command {
            let e = self.live_result(run)?;
            return if sender.by.is_none() && sender.proof.is_some() && sender.proof == e.secret {
                Ok(())
            } else {
                Err("this result needs the credential of the live scheduled session".into())
            };
        }
        if let Some(proof) = &sender.proof
            && let Some(e) = self
                .schedule_runs
                .values()
                .find(|e| e.secret.as_ref() == Some(proof))
        {
            if sender.by.is_some() {
                return Err("a scheduled session's credential names no agent".into());
            }
            return self.scheduled_may(self.live_result(&e.id)?, command);
        }
        let carried = sender.proof.as_ref().and_then(|p| self.holder(p));
        if command.changes() && self.discusses(sender) {
            return Err("a discussion session is read-only".into());
        }
        let analyst_cases = matches!(command, Command::Cases { .. })
            && sender
                .by
                .as_ref()
                .and_then(|b| self.agents.get(b))
                .is_some_and(|a| a.role == crate::model::Role::Analyst);
        if command.person_only() && !analyst_cases {
            let name = command.name();
            if let Some(by) = sender.by.as_ref().or(carried.map(|a| &a.id)) {
                if matches!(
                    command,
                    Command::Docs { .. }
                        | Command::Sessions { .. }
                        | Command::Show { on: Some(_), .. }
                        | Command::Called { .. }
                        | Command::Points { .. }
                        | Command::ResumeAgent { .. }
                ) {
                    return Err(format!("{name} is a person's command: {by} is an agent"));
                }
                if matches!(command, Command::StartStage { .. }) {
                    return Err(format!("only a person can start a stage: {by} is an agent"));
                }
                if matches!(command, Command::Preview { .. }) {
                    return Err(format!(
                        "only a person can preview a stage prompt: {by} is an agent"
                    ));
                }
                if matches!(
                    command,
                    Command::PreviewWorkflow { .. } | Command::ApplyWorkflow { .. }
                ) {
                    return Err(format!(
                        "only a person can change workflow controls: {by} is an agent"
                    ));
                }
                if matches!(command, Command::Schedule { .. }) {
                    return Err(format!(
                        "changing a schedule is a person's: {by} is an agent"
                    ));
                }
                if matches!(command, Command::Emit { .. }) {
                    return Err(format!("only a person can emit a change: {by} is an agent"));
                }
                if matches!(
                    command,
                    Command::Order { .. }
                        | Command::Version {
                            target: crate::version::Target::Order { .. }
                        }
                ) {
                    return Err(format!("order is a person's alone: {by} is an agent"));
                }
                return Err(format!(
                    "{name} is a person's alone: {by} is an agent, and no agent may read or \
                     build eval cases"
                ));
            }
            if sender.proof.is_some() {
                return Err(format!(
                    "{name} is a person's alone and the request carries an agent's secret"
                ));
            }
            return match &sender.peer {
                Peer::Person => Ok(()),
                Peer::Unproven { why: None } => Err(format!(
                    "{name} is a person's command and the request carries no person token: an \
                     agent may not run it; a person runs it from a terminal, or with \
                     {PERSON_VAR} set"
                )),
                Peer::Unproven { why: Some(why) } => Err(format!(
                    "{name} is a person's alone and the person token it carries could not be \
                     checked: {why}"
                )),
            };
        }
        let Some(by) = &sender.by else {
            if !command.changes() && !matches!(command, Command::Hear) {
                return Ok(());
            }
            let name = command.name();
            if let Some(agent) = carried {
                return Err(format!(
                    "{name} names no agent but carries {}'s secret: an agent may not run a \
                     person's command",
                    agent.id
                ));
            }
            return match &sender.peer {
                Peer::Person => Ok(()),
                Peer::Unproven { why: None } => Err(format!(
                    "{name} is a person's command and the request carries no person token: an \
                     agent may not run it; a person runs it from a terminal, or with \
                     {PERSON_VAR} set"
                )),
                Peer::Unproven { why: Some(why) } => Err(format!(
                    "{name} is a person's command and the person token it carries could not be \
                     checked: {why}"
                )),
            };
        };
        let Some(agent) = self.agents.get(by) else {
            return Err(format!("{by} is not an agent this daemon started"));
        };
        if agent.state == AgentState::Ended {
            return Err(format!(
                "{by} has ended, so no request may name it; an agent the issue still needs \
                 is started again with a new id"
            ));
        }
        match (&agent.secret_digest, &sender.proof, carried) {
            (_, _, Some(other)) if other.id != *by => Err(format!(
                "the request names {by} but carries {}'s secret, not {by}'s",
                other.id
            )),
            (Some(_), None, _) => Err(format!(
                "the request names {by} but carries no secret: {by}'s commands need the \
                 TEMET_WORK_AGENT_TOKEN it was started with"
            )),
            (Some(digest), Some(proof), _) if digest != proof => Err(format!(
                "the request names {by} but its secret is wrong: {by}'s commands need the \
                 TEMET_WORK_AGENT_TOKEN it was started with"
            )),
            _ => self.hidden_from(Some(by), command),
        }
    }
}

impl Command {
    /// The command's name, as the command line spells it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ReadRepo { .. } => "read_repo",
            Self::AddProject { .. } => "add_project",
            Self::Machine { .. } => "machine",
            Self::Status => "status",
            Self::View => "view",
            Self::Watch => "watch",
            Self::WatchSummary => "watch_summary",
            Self::Follow { .. } => "follow",
            Self::Unfollow { .. } => "unfollow",
            Self::Health => "health",
            Self::ReportProblem { .. } => "report_problem",
            Self::List { .. } => "list",
            Self::Repo { .. } => "repo",
            Self::Pulls { .. } => "pulls",
            Self::Pull { .. } => "pull",
            Self::Write { .. } => "write",
            Self::Functions { .. } => "functions",
            Self::Issue { .. } => "issue",
            Self::Closed { .. } => "closed",
            Self::ClosedMilestone { .. } => "closed_milestone",
            Self::Screen { .. } => "screen",
            Self::Change { .. } => "change",
            Self::ProjectOf { .. } => "project-of",
            Self::Offers { .. } => "offers",
            Self::Docs { .. } => "docs",
            Self::Sessions { .. } => "sessions",
            Self::Show { .. } => "show",
            Self::Search { .. } | Self::SearchIssues { .. } => "search",
            Self::Code { .. } => "code",
            Self::Ci { .. } => "ci",
            Self::Plan { .. } => "plan",
            Self::PlanStages { .. } => "plan_stages",
            Self::Ready { .. } => "ready",
            Self::Review { .. } => "review",
            Self::Set { .. } => "set",
            Self::Unset { .. } => "unset",
            Self::Settings { .. } => "settings",
            Self::Version { .. } => "version",
            Self::Rule { .. } => "rule",
            Self::Arbitrate { .. } => "arbitrate",
            Self::Choose { .. } => "choose",
            Self::Tell { .. } => "tell",
            Self::Ask { .. } => "ask",
            Self::Answer { .. } => "answer",
            Self::Questions { .. } => "questions",
            Self::Refusal => "refusal",
            Self::Hear => "hear",
            Self::Heard { .. } => "heard",
            Self::RunNote { .. } | Self::Note { .. } => "note",
            Self::Notes { .. } | Self::NotesAsRead { .. } => "notes",
            Self::PreviewWorkflow { .. } => "preview_workflow",
            Self::ApplyWorkflow { .. } => "apply_workflow",
            Self::SetWorkflow { .. } => "set_workflow",
            Self::Workflow { .. } => "workflow",
            Self::StartStep { .. } => "start_step",
            Self::ChangeStep { .. } => "change_step",
            Self::EndStep { .. } => "end_step",
            Self::RenewSteps { .. } => "renew_steps",
            Self::Steps { .. } => "steps",
            Self::Called { .. } => "called",
            Self::Points { .. } => "points",
            Self::ImportSteps { .. } => "import_steps",
            Self::Order { .. } => "order",
            Self::SetRecord { .. } => "set_record",
            Self::RemoveRecord { .. } => "remove_record",
            Self::Records { .. } => "records",
            Self::KeepText { .. } => "keep_text",
            Self::Text { .. } => "text",
            Self::TakeLease { .. } => "take_lease",
            Self::RenewLease { .. } => "renew_lease",
            Self::GiveLease { .. } => "give_lease",
            Self::Leases { .. } => "leases",
            Self::Schedule { .. } => "schedule",
            Self::Changes { .. } => "changes",
            Self::Emit { .. } => "emit",
            Self::Timeline { .. } => "timeline",
            Self::Runs { .. } => "runs",
            Self::Merged { .. } => "merged",
            Self::Scores { .. } => "scores",
            Self::Decisions { .. } => "decisions",
            Self::BuildCases { .. } => "cases build",
            Self::Cases { .. } => "cases",
            Self::Overturn { .. } => "overturn",
            Self::Proposal { .. } => "proposal",
            Self::Trial { .. } => "trial",
            Self::ExperimentStart { .. } => "experiment",
            Self::Experiments => "experiments",
            Self::Notices { .. } => "notices",
            Self::DismissNotice { .. } => "notices dismiss",
            Self::File { .. } => "file",
            Self::Depend { .. } => "depend",
            Self::Investigated { .. } => "investigated",
            Self::Offer { .. } => "offer",
            Self::Analysed { .. } => "analysed",
            Self::Offerings => "offerings",
            Self::Preview { .. } | Self::BriefParts { .. } => "brief",
            Self::OverturnOffering { .. } => "offering overturn",
            Self::Refine { .. } => "refine",
            Self::ReadTracker { .. } => "read-tracker",
            Self::Tidy { .. } => "tidy",
            Self::Hold => "hold",
            Self::Resume => "resume",
            Self::RunMilestone { .. } => "milestone run",
            Self::PauseMilestone { .. } => "milestone pause",
            Self::ResumeMilestone { .. } => "milestone resume",
            Self::StopMilestone { .. } => "milestone stop",
            Self::CancelMilestoneAt { .. } => "milestone cancel",
            Self::Move { .. } => "move",
            Self::ResumeAgent { .. } => "resume_agent",
            Self::Stop { .. } => "stop",
            Self::Start { .. } => "start",
            Self::StartStage { .. } => "start_stage",
            Self::Warm { .. } => "warm",
            Self::Assign { .. } => "assign",
            Self::Unassign { .. } => "unassign",
        }
    }

    /// Whether the command changes anything; `status`, `view`, `issue`, `closed`,
    /// `screen`, `change`, `show`, `search`, `code`, `ci` and `settings` only read.
    pub fn changes(&self) -> bool {
        if let Self::Schedule { verb, .. } = self {
            return verb.changes();
        }
        !matches!(
            self,
            Self::Status
                | Self::View
                | Self::Watch
                | Self::WatchSummary
                | Self::Follow { .. }
                | Self::Unfollow { .. }
                | Self::Health
                | Self::List { .. }
                | Self::Repo { .. }
                | Self::Pulls { .. }
                | Self::Pull { .. }
                | Self::ReadRepo { .. }
                | Self::Functions { .. }
                | Self::Issue { .. }
                | Self::Closed { .. }
                | Self::ClosedMilestone { .. }
                | Self::Screen { .. }
                | Self::Change { .. }
                | Self::ProjectOf { .. }
                | Self::Offers { .. }
                | Self::Docs { .. }
                | Self::Sessions { .. }
                | Self::Show { .. }
                | Self::Search { .. }
                | Self::Code { .. }
                | Self::SearchIssues { .. }
                | Self::Ci { .. }
                | Self::Settings { .. }
                | Self::Version { .. }
                | Self::Hear
                | Self::Notes { .. }
                | Self::NotesAsRead { .. }
                | Self::PreviewWorkflow { .. }
                | Self::Workflow { .. }
                | Self::Steps { .. }
                | Self::Records { .. }
                | Self::Text { .. }
                | Self::Leases { .. }
                | Self::Changes { .. }
                | Self::Timeline { .. }
                | Self::Runs { .. }
                | Self::Merged { .. }
                | Self::Scores { .. }
                | Self::Experiments
                | Self::Notices { .. }
                | Self::Questions { .. }
                | Self::Decisions { .. }
                | Self::Cases { .. }
                | Self::Offerings
                | Self::Preview { .. }
                | Self::Called { .. }
                | Self::Points { .. }
                | Self::BriefParts { .. }
        )
    }

    /// Whether this command needs a person token even for a read.
    pub fn person_only(&self) -> bool {
        if let Self::Schedule { verb, .. } = self {
            return verb.changes();
        }
        matches!(
            self,
            Self::Preview { .. }
                | Self::Docs { .. }
                | Self::Sessions { .. }
                | Self::Show { on: Some(_), .. }
                | Self::StartStage { .. }
                | Self::Warm { .. }
                | Self::Called { .. }
                | Self::Points { .. }
                | Self::ResumeAgent { .. }
                | Self::PreviewWorkflow { .. }
                | Self::ApplyWorkflow { .. }
                | Self::Cases { .. }
                | Self::BuildCases { .. }
                | Self::Emit { .. }
                | Self::Order { .. }
                | Self::Version {
                    target: crate::version::Target::Order { .. }
                }
        )
    }

    /// Whether a part answers the command with what it reads from where code
    /// is kept: `change`, `show`, `search`, `code`, `offers` and `ci` ([`crate::Part::read`]).
    pub fn reads_code(&self) -> bool {
        matches!(
            self,
            Self::Change { .. }
                | Self::Show { on: None, .. }
                | Self::Docs { .. }
                | Self::Search { .. }
                | Self::Code { .. }
                | Self::Offers { .. }
                | Self::Ci { .. }
        )
    }

    /// Whether a part answers a code, folder, issue, repository or pull request read.
    pub fn read_by_a_part(&self) -> bool {
        self.reads_code()
            || matches!(self, Self::Sessions { .. } | Self::Show { on: Some(_), .. })
            || matches!(
                self,
                Self::Preview { .. }
                    | Self::Called { .. }
                    | Self::Points { .. }
                    | Self::List { .. }
                    | Self::Repo { .. }
                    | Self::Pulls { .. }
                    | Self::Pull { .. }
                    | Self::ClosedMilestone { .. }
                    | Self::ProjectOf { .. }
                    | Self::SearchIssues { .. }
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Event, Verdict};
    use crate::ids::{GroupId, IssueId, MachineId, RuleId};
    use crate::model::Role;

    fn d(s: &str) -> Digest {
        Digest(s.repeat(64 / s.len()))
    }

    fn started(id: &str, role: Role, digest: Option<Digest>) -> Event {
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(id),
            group: GroupId::new("watch"),
            role,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: digest,
            runtime: None,
            model: None,
            session_id: None,
        }
    }

    /// An author and a reviewer with secrets, an arbiter started before secrets
    /// existed, and two agents that have ended: a reviewer with no digest and
    /// one with a digest.
    fn world() -> World {
        World::replay(&[
            started("author-1", Role::Author, Some(d("a"))),
            started("reviewer-1", Role::Reviewer, Some(d("b"))),
            started("arbiter-1", Role::Arbiter, None),
            started("reviewer-0", Role::Reviewer, None),
            started("reviewer-2", Role::Reviewer, Some(d("e"))),
            Event::AgentChanged {
                agent: AgentId::new("reviewer-0"),
                state: crate::model::AgentState::Ended,
                lost: false,
            },
            Event::AgentChanged {
                agent: AgentId::new("reviewer-2"),
                state: crate::model::AgentState::Ended,
                lost: false,
            },
        ])
        .0
    }

    fn sender(by: Option<&str>, proof: Option<&str>, peer: Peer) -> Sender {
        Sender {
            by: by.map(AgentId::new),
            proof: proof.map(d),
            peer,
        }
    }

    fn approve() -> Command {
        Command::Review {
            issue: IssueId::new("ankh", "1"),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        }
    }

    /// Every command that is a person's alone, as the issue names them, and the
    /// other person's commands that change something.
    fn persons() -> Vec<Command> {
        let issue = IssueId::new("ankh", "1");
        vec![
            Command::Tidy {
                project: None,
                dry_run: true,
            },
            Command::ReadTracker {
                project: issue.project.clone(),
            },
            Command::Hold,
            Command::Resume,
            Command::Move {
                guard: crate::version::Guard::FORCE,
                issue: issue.clone(),
                stage: "new".into(),
            },
            Command::Overturn {
                decision: crate::ids::DecisionId(1),
                option: 1,
                reason: "Vimes says no".into(),
            },
            Command::Set {
                guard: crate::version::Guard::FORCE,
                target: crate::settings::Target::Global,
                role: None,
                key: "model".into(),
                value: "opus".into(),
            },
            Command::Proposal {
                rule: RuleId(1),
                keep: true,
            },
            Command::Trial { rule: RuleId(1) },
            Command::ExperimentStart {
                start: Box::new(crate::experiment::Start {
                    project: crate::ids::ProjectId::new("ankh"),
                    variant: crate::experiment::Variant::Stages {
                        stages: vec![serde_json::json!({"name": "plan"})],
                    },
                    share: 50,
                    judge: crate::experiment::Judge {
                        score: "rounds".into(),
                        better: crate::experiment::Better::Lower,
                    },
                    size: 5,
                    budget: crate::experiment::Budget::default(),
                    origin: crate::experiment::Origin::Person("Sam Vimes".into()),
                    replay: Vec::new(),
                }),
            },
            Command::Refine {
                issue: issue.clone(),
                title: Some("The gate shuts at dusk".into()),
                checks: None,
                send: true,
            },
            Command::Stop {
                agent: AgentId::new("reviewer-1"),
            },
            Command::Start { issue },
        ]
    }

    fn reads() -> Vec<Command> {
        vec![
            Command::Status,
            Command::View,
            Command::Issue {
                json: false,
                issue: IssueId::new("ankh", "1"),
            },
            Command::Closed {
                group: GroupId::new("watch"),
            },
            Command::ClosedMilestone {
                project: crate::ids::ProjectId::new("ankh"),
                milestone: 2,
                days: crate::closed::DEFAULT_DAYS,
            },
            Command::Screen {
                agent: AgentId::new("author-1"),
            },
            Command::Settings {
                json: false,
                target: crate::settings::Target::Global,
                role: None,
            },
        ]
    }

    #[test]
    fn a_persons_change_needs_a_checked_person_token_and_no_agents_secret_and_a_digest_is_lowercase_hex()
     {
        assert_eq!(Digest::from_bytes(&[0, 0xab, 0x10]).0, "00ab10");

        let w = world();
        for command in persons() {
            assert!(command.changes(), "{command:?}");
            let name = command.name();
            let why = w
                .admit(&sender(None, None, Peer::NONE), &command)
                .expect_err("no person token");
            assert_eq!(
                why,
                format!(
                    "{name} is a person's command and the request carries no person token: an \
                     agent may not run it; a person runs it from a terminal, or with \
                     TEMET_WORK_PERSON_TOKEN set"
                )
            );
            assert_eq!(
                w.admit(&sender(None, None, Peer::Person), &command),
                Ok(()),
                "{command:?}"
            );
        }
        for read in reads() {
            assert_eq!(
                w.admit(&sender(None, None, Peer::NONE), &read),
                Ok(()),
                "{read:?}"
            );
        }

        let w = world();
        let peer = Peer::Unproven {
            why: Some(
                "the token file /home/vimes/.config/temet-work/person-token can be read \
                       or changed by others than its user (mode 0644)"
                    .into(),
            ),
        };
        let why = w
            .admit(&sender(None, None, peer), &Command::Hold)
            .expect_err("refused");
        assert!(
            why.starts_with("hold is a person's command and the person token it carries could not")
                && why.contains("person-token")
                && why.contains("0644"),
            "{why}"
        );

        let w = world();
        for command in persons() {
            let name = command.name();
            let why = w
                .admit(&sender(None, Some("a"), Peer::Person), &command)
                .expect_err("an agent's secret");
            assert_eq!(
                why,
                format!(
                    "{name} names no agent but carries author-1's secret: an agent may not run \
                     a person's command"
                )
            );
        }
        assert_eq!(
            w.admit(&sender(None, Some("f"), Peer::Person), &Command::Hold),
            Ok(())
        );
    }

    fn a_scheduled_session_reads_and_tidies_its_project_when_its_schedule_allows_it(
        w: &World,
        run: &crate::schedule_run::Execution,
    ) {
        use crate::schedule::{Action, ResultOfRun, Verb};
        let session = sender(None, Some("a"), Peer::NONE);
        let watch = run.window.project.clone();
        let tidy = |project: Option<&str>| Command::Tidy {
            project: project.map(crate::ids::ProjectId::new),
            dry_run: false,
        };
        let schedule = |verb| Command::Schedule {
            project: watch.clone(),
            verb,
        };
        let ring = || Verb::Run {
            name: "bell".into(),
        };
        let mut cleanup = w.clone();
        let e = cleanup.schedule_runs.get_mut(&run.key()).unwrap();
        e.run.work.action = Action::Session {
            skill: Some("temet-work:morning-cleanup".into()),
            brief: None,
        };
        e.run
            .work
            .options
            .insert("allow".into(), serde_json::json!(["tidy"]));
        let mut ended = cleanup.clone();
        ended.schedule_runs.get_mut(&run.key()).unwrap().result = Some(ResultOfRun::Passed);
        let mut away = cleanup.clone();
        away.claims = Some(crate::Claims::default());
        for (case, w, command, taken) in [
            ("a read", w, schedule(Verb::List), true),
            ("a report", w, Command::Status, true),
            (
                "a person's read",
                w,
                Command::Docs {
                    project: watch.clone(),
                },
                false,
            ),
            ("a run now", &cleanup, schedule(ring()), false),
            (
                "a schedule that allows nothing",
                w,
                tidy(Some("watch")),
                false,
            ),
            ("the cleanup", &cleanup, tidy(Some("watch")), true),
            ("another project", &cleanup, tidy(Some("yard")), false),
            ("every project", &cleanup, tidy(None), false),
            ("an ended run", &ended, tidy(Some("watch")), false),
            (
                "another daemon's project",
                &away,
                tidy(Some("watch")),
                false,
            ),
        ] {
            assert_eq!(w.admit(&session, &command).is_ok(), taken, "{case}");
        }
        for (who, command, taken) in [
            (
                sender(Some("author-1"), Some("a"), Peer::NONE),
                Verb::List,
                true,
            ),
            (
                sender(Some("author-1"), Some("a"), Peer::NONE),
                ring(),
                false,
            ),
            (sender(None, None, Peer::NONE), ring(), false),
            (sender(None, None, Peer::Person), ring(), true),
        ] {
            let command = schedule(command);
            assert_eq!(
                world().admit(&who, &command).is_ok(),
                taken,
                "{who:?} {command:?}"
            );
        }
    }

    #[test]
    fn an_agent_is_taken_by_its_secret_or_older_id_refused_once_ended_and_its_refine_refused_by_the_loop()
     {
        let w = world();
        let (scheduled, run) = crate::schedule::tests::matched_execution();
        let result = |id: String| Command::RunNote {
            run: id,
            text: "Watch report".into(),
        };
        for author in [
            sender(None, None, Peer::Person),
            sender(Some("author-1"), Some("a"), Peer::NONE),
            sender(None, Some("d"), Peer::NONE),
        ] {
            let why = scheduled
                .admit(&author, &result(run.id.clone()))
                .unwrap_err();
            assert!(!why.contains(&d("a").0) && !why.contains(&d("d").0));
        }
        let session = sender(None, Some("a"), Peer::NONE);
        assert!(scheduled.admit(&session, &result("wrong".into())).is_err());
        assert!(scheduled.admit(&session, &Command::Hold).is_err());
        assert!(scheduled.admit(&session, &result(run.id.clone())).is_ok());
        a_scheduled_session_reads_and_tidies_its_project_when_its_schedule_allows_it(
            &scheduled, &run,
        );
        let mut discussion = w.clone();
        discussion
            .agents
            .get_mut(&AgentId::new("reviewer-1"))
            .unwrap()
            .discussion = Some(1);
        let who = sender(Some("reviewer-1"), Some("b"), Peer::NONE);
        assert!(
            discussion
                .admit(&who, &approve())
                .unwrap_err()
                .contains("read-only")
        );
        let review = |s: Sender| w.admit(&s, &approve());
        assert_eq!(
            review(sender(Some("reviewer-1"), Some("b"), Peer::NONE)),
            Ok(())
        );
        let missing = review(sender(Some("reviewer-1"), None, Peer::NONE)).expect_err("no");
        assert!(
            missing.contains("reviewer-1") && missing.contains("no secret"),
            "{missing}"
        );
        let wrong = review(sender(Some("reviewer-1"), Some("c"), Peer::NONE)).expect_err("no");
        assert!(
            wrong.contains("reviewer-1") && wrong.contains("wrong"),
            "{wrong}"
        );
        let swapped = review(sender(Some("reviewer-1"), Some("a"), Peer::NONE)).expect_err("no");
        assert_eq!(
            swapped,
            "the request names reviewer-1 but carries author-1's secret, not reviewer-1's"
        );
        let unknown = review(sender(Some("reviewer-9"), Some("b"), Peer::NONE)).expect_err("no");
        assert_eq!(unknown, "reviewer-9 is not an agent this daemon started");
        let unnamed = sender(Some("reviewer-1"), None, Peer::NONE);
        assert!(w.admit(&unnamed, &Command::Status).is_err());
        assert_eq!(
            w.admit(&unnamed, &Command::View),
            w.admit(&unnamed, &Command::Status)
        );
        let named = sender(Some("reviewer-1"), Some("b"), Peer::NONE);
        assert_eq!(w.admit(&named, &Command::View), Ok(()));
        let person = sender(Some("reviewer-1"), None, Peer::Person);
        assert_eq!(review(person), Err(missing));

        let w = world();
        let rule = Command::Rule {
            issue: IssueId::new("ankh", "1"),
            approve: true,
            reason: "fine".into(),
            question: None,
        };
        assert_eq!(
            w.admit(&sender(Some("arbiter-1"), None, Peer::NONE), &rule),
            Ok(())
        );

        let w = world();
        for peer in [Peer::NONE, Peer::Person] {
            assert_eq!(
                w.admit(&sender(Some("reviewer-0"), None, peer), &approve()),
                Err(
                    "reviewer-0 has ended, so no request may name it; an agent the issue \
                     still needs is started again with a new id"
                        .into()
                )
            );
        }
        let why = w
            .admit(
                &sender(Some("reviewer-2"), Some("e"), Peer::NONE),
                &Command::Status,
            )
            .expect_err("refused");
        assert!(why.starts_with("reviewer-2 has ended"), "{why}");
        let view = w.admit(
            &sender(Some("reviewer-2"), Some("e"), Peer::NONE),
            &Command::View,
        );
        assert_eq!(view, Err(why));

        let w = world();
        let refine = Command::Refine {
            issue: IssueId::new("ankh", "1"),
            title: Some("The gate shuts at dusk".into()),
            checks: None,
            send: true,
        };
        assert_eq!(
            w.admit(&sender(Some("author-1"), Some("a"), Peer::NONE), &refine),
            Ok(())
        );
        let why = w
            .events(Some(&AgentId::new("author-1")), &refine)
            .expect_err("refused by the loop");
        assert!(
            why.starts_with("refine is a person's: author-1 is an agent"),
            "{why}"
        );
    }
}
