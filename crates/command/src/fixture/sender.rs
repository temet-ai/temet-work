use crate::sender::Peer;
use crate::sender::Sender;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::model::Role;
use temet_work_model::sender::Digest;
use temet_work_world::world::World;

pub fn d(s: &str) -> Digest {
    Digest(s.repeat(64 / s.len()))
}

pub fn started(id: &str, role: Role, digest: Option<Digest>) -> Event {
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
pub fn world() -> World {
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

pub fn sender(by: Option<&str>, proof: Option<&str>, peer: Peer) -> Sender {
    Sender {
        by: by.map(AgentId::new),
        proof: proof.map(d),
        peer,
    }
}
