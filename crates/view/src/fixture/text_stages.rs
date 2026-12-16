use temet_work_model::event::Event;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::MilestoneId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentSpec;
use temet_work_model::model::FolderKind;
use temet_work_model::model::Role;
use temet_work_model::model::Step;
use temet_work_world::world::World;

pub fn rota(key: &str) -> IssueId {
    IssueId::new("rota", key)
}

pub fn agent(id: &str, runtime: &str, model: &str, effort: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: runtime.into(),
        model: model.into(),
        effort: Some(effort.into()),
        escalate_to: None,
    }
}

/// Group `id` over rota's milestone Next, doing `does` with `agents`.
pub fn group(id: &str, does: &[Step], agents: &[(Role, AgentSpec)]) -> Event {
    Event::GroupCreated {
        group: GroupId::new(id),
        name: format!("The {id}"),
        projects: vec![ProjectId::new("rota")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Next")],
        refining_at_once: 2,
        model: None,
        queue_low: Some(5),
        investigate_every: None,
        does: Some(does.to_vec()),
        agents: agents.iter().cloned().collect(),
    }
}

pub fn sync(key: &str, milestone: Option<&str>) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: rota(key),
        title: format!("Light lamp {key}"),
        milestone: milestone.map(MilestoneId::new),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed: false,
    }
}

/// rota, with groups that plan, author and research its Next issues but none
/// that reviews, so rota#12 waits for a reviewer, and issues in Later,
/// Someday and no milestone, which no group takes.
pub fn split() -> World {
    let deep = agent("deep", "alpha", "opus", "high");
    let coder = agent("coder", "beta", "gpt-x", "medium");
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("rota"),
            tracker: "fake".into(),
            name: "ankh-morpork/rota".into(),
            code_host: None,
            repo: None,
        },
        group("planning", &[Step::Refine], &[(Role::Refiner, deep)]),
        group("makers", &[Step::Author], &[(Role::Author, coder)]),
        group("research", &[Step::Investigate], &[]),
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("rota"),
            machine: MachineId::new("morpork"),
            path: "/srv/rota/f1".into(),
            kind: FolderKind::Clone,
        },
        sync("12", Some("Next")),
        Event::PlanWritten {
            issue: rota("12"),
            plan: Default::default(),
        },
        Event::PullRequestReady {
            issue: rota("12"),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        sync("30", Some("Next")),
        sync("40", None),
        sync("50", Some("Someday")),
        sync("51", Some("Someday")),
    ];
    events.extend(["20", "21", "22", "23"].map(|k| sync(k, Some("Later"))));
    World::replay(&events).0
}
