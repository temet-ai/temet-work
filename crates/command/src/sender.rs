//! Who sent a request, and whether the daemon takes the sender at its word: an
//! agent by its secret ([`SECRET_VAR`](crate::launch::SECRET_VAR)), of which the log
//! keeps and the core compares only the SHA-256 digest, and a person by [`PERSON_VAR`].

pub use temet_work_model::sender::Digest;

use crate::command::Command;
use crate::ids::AgentId;
use crate::launch::PERSON_VAR;
use crate::model::{Agent, AgentState};
use crate::world::World;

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

/// The agent this daemon started with the secret whose digest is `digest`.
fn holder<'w>(world: &'w World, digest: &Digest) -> Option<&'w Agent> {
    world
        .agents
        .values()
        .find(|a| a.secret_digest.as_ref() == Some(digest))
}

/// Whether `sender` is a discussion session, by the agent it names or by the one whose
/// secret it carries, whatever it names.
pub fn discusses(world: &World, sender: &Sender) -> bool {
    let named = sender.by.as_ref().and_then(|id| world.agents.get(id));
    let carried = sender.proof.as_ref().and_then(|p| holder(world, p));
    [named, carried]
        .into_iter()
        .flatten()
        .any(|a| a.discussion.is_some())
}

/// Why the daemon does not take `sender` at its word for `command`. A request
/// naming a live agent needs its secret; one naming no agent that changes something
/// needs the person token ([`Peer::Person`]) and is refused if it carries an agent's secret.
pub fn admit(world: &World, sender: &Sender, command: &Command) -> Result<(), String> {
    if let Command::RunNote { run, .. } = command {
        let e = crate::schedule_run::live_result(world, run)?;
        return if sender.by.is_none() && sender.proof.is_some() && sender.proof == e.secret {
            Ok(())
        } else {
            Err("this result needs the credential of the live scheduled session".into())
        };
    }
    if let Some(proof) = &sender.proof
        && let Some(e) = world
            .schedule_runs
            .values()
            .find(|e| e.secret.as_ref() == Some(proof))
    {
        if sender.by.is_some() {
            return Err("a scheduled session's credential names no agent".into());
        }
        return crate::schedule::scheduled_may(
            world,
            crate::schedule_run::live_result(world, &e.id)?,
            command,
        );
    }
    let carried = sender.proof.as_ref().and_then(|p| holder(world, p));
    if command.changes() && discusses(world, sender) {
        return Err("a discussion session is read-only".into());
    }
    let analyst_cases = matches!(command, Command::Cases { .. })
        && sender
            .by
            .as_ref()
            .and_then(|b| world.agents.get(b))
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
    let Some(agent) = world.agents.get(by) else {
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
        _ => crate::offering::hidden_from(world, Some(by), command),
    }
}

#[cfg(test)]
mod tests {
    pub(crate) use crate::fixture::sender::{sender, world};

    use super::*;
    use crate::ids::{GroupId, IssueId, RuleId};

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
            let why = crate::sender::admit(&w, &sender(None, None, Peer::NONE), &command)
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
                crate::sender::admit(&w, &sender(None, None, Peer::Person), &command),
                Ok(()),
                "{command:?}"
            );
        }
        for read in reads() {
            assert_eq!(
                crate::sender::admit(&w, &sender(None, None, Peer::NONE), &read),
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
        let why = crate::sender::admit(&w, &sender(None, None, peer), &Command::Hold)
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
            let why = crate::sender::admit(&w, &sender(None, Some("a"), Peer::Person), &command)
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
            crate::sender::admit(&w, &sender(None, Some("f"), Peer::Person), &Command::Hold),
            Ok(())
        );
    }
}
