use crate::command::Commands as _;
use std::collections::BTreeMap;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Check;
use temet_work_model::model::CheckState::Passed;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_world::world::World;

pub fn watch4() -> IssueId {
    IssueId::new("watch", "4")
}

pub fn started(agent: &str, role: Role) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("night-watch"),
        role,
        issue: Some(watch4()),
        machine: MachineId::new("pseudopolis"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

/// `watch#4` being refined by refiner-1, with author-2, reviewer-3 and
/// arbiter-5 started, and `rounds` review rounds before an arbiter rules.
pub fn refining(rounds: u64) -> World {
    let events = [
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("yard-1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/pseudopolis-yard/watch".into(),
            kind: Default::default(),
        },
        Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(rounds),
            by: "person".into(),
        },
        Event::GroupCreated {
            group: GroupId::new("night-watch"),
            name: "Night Watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch4(),
            title: "Ring the bells".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 4,
            from_outside: false,
            closed: false,
        },
        started("refiner-1", Role::Refiner),
    ];
    World::replay(&events).0
}

/// The events `command` from `by` becomes, or why it is refused. A reviewer
/// hears of its round first.
pub fn events(w: &mut World, by: &str, command: &Command) -> Result<Vec<Event>, String> {
    if matches!(command, Command::Review { .. }) {
        w.apply(&Event::Told {
            issue: watch4(),
            upto: 0,
        });
    }
    w.events(Some(&AgentId::new(by)), command)
}

/// Runs `command` from `by`, applies what it becomes and returns what that asks
/// for.
pub fn run(w: &mut World, by: &str, command: &Command) -> Vec<Effect> {
    events(w, by, command)
        .unwrap_or_else(|e| panic!("{by} is refused: {e}"))
        .iter()
        .flat_map(|e| w.apply(e))
        .collect()
}

pub fn plan() -> Command {
    Command::Plan {
        issue: watch4(),
        plan: Plan {
            checks: vec![
                Check::new("the bell rings at midnight", "listening at the tower"),
                Check {
                    state: Some(Passed),
                    ..Check::new("the rope holds", "hanging a troll from it")
                },
            ],
            ..Plan::default()
        },
    }
}

pub fn ready(replies: &[&str]) -> Command {
    Command::Ready {
        issue: watch4(),
        pull: Some("41".into()),
        pulls: BTreeMap::new(),
        replies: replies.iter().map(ToString::to_string).collect(),
    }
}

pub fn block(points: &[&str], failed: &[usize], open: &[usize]) -> Command {
    review(Some(points), failed, open)
}

pub fn review(points: Option<&[&str]>, failed: &[usize], open: &[usize]) -> Command {
    Command::Review {
        issue: watch4(),
        verdict: match points {
            None => Verdict::Approve,
            Some(points) => Verdict::Block {
                points: points.iter().map(ToString::to_string).collect(),
            },
        },
        failed: failed.to_vec(),
        open: open.to_vec(),
    }
}
