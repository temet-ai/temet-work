use crate::effect::Effect;
use crate::event::Event;
use crate::event::Verdict;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::ProjectId;
use crate::model::Role;
use crate::settings::Scope;
use crate::settings::Value;
use crate::world::World;

pub fn id(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

/// Two projects, ankh and klatch, each with a folder per issue, one group over both
/// that refines everything at once, and issues ankh#1, ankh#2 and klatch#1, all being
/// worked on.
pub fn working() -> World {
    let mut events = Vec::new();
    for project in ["ankh", "klatch"] {
        events.push(Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "t".into(),
            name: format!("city/{project}"),
            code_host: None,
            repo: None,
        });
    }
    for (folder, project) in [("a1", "ankh"), ("a2", "ankh"), ("k1", "klatch")] {
        events.push(Event::FolderAdded {
            folder: FolderId::new(folder),
            project: ProjectId::new(project),
            machine: MachineId::new("morpork"),
            path: format!("/srv/{folder}"),
            kind: Default::default(),
        });
    }
    events.push(Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh"), ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    for (n, (project, key)) in [("ankh", "1"), ("ankh", "2"), ("klatch", "1")]
        .into_iter()
        .enumerate()
    {
        events.push(Event::IssueSynced {
            labels: None,
            issue: id(project, key),
            title: format!("{project} {key}"),
            milestone: None,
            depends_on: vec![],
            order: n as u64,
            from_outside: false,
            closed: false,
        });
    }
    for (project, key) in [("ankh", "1"), ("ankh", "2"), ("klatch", "1")] {
        events.push(Event::PlanWritten {
            issue: id(project, key),
            plan: crate::model::Plan::default(),
        });
    }
    let (w, _) = World::replay(&events);
    w
}

pub fn set(w: &mut World, scope: Scope, role: Option<Role>, key: &str, value: Value) {
    w.apply(&Event::SettingSet {
        scope,
        role,
        key: key.into(),
        value,
        by: "person".into(),
    });
}

/// Sends `issue` into review and has the reviewer block round `round`.
pub fn blocked(w: &mut World, issue: &IssueId, round: u8) -> Vec<Effect> {
    w.apply(&Event::PullRequestReady {
        issue: issue.clone(),
        pull: Some("1".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue.clone(),
        round,
        verdict: Verdict::Block {
            points: vec!["fix it".into()],
        },
        failed: None,
        open: None,
    })
}

/// Names, for each role in `agents`, the agent group watch starts it as: its
/// id, runtime, model and effort, as the machine file's `[[agent]]`s do.
pub fn name_agents(w: &mut World, agents: &[(Role, &str, &str, &str, Option<&str>)]) {
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh"), ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: agents
            .iter()
            .map(|(role, agent, runtime, model, effort)| {
                (
                    *role,
                    crate::model::AgentSpec {
                        id: (*agent).into(),
                        runtime: (*runtime).into(),
                        model: (*model).into(),
                        effort: effort.map(Into::into),
                        escalate_to: None,
                    },
                )
            })
            .collect(),
    });
}
