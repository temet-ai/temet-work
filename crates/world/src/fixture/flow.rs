use crate::effect::Effect;
use crate::event::Event;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Role;
use crate::model::Stage as IssueStage;
use crate::world::World;
use std::path::Path;
use temet_work_model::flow::FILE;
use temet_work_model::flow::Facts;

pub const OWN: &str = include_str!("../../../../tests/fixtures/stage-files/own/.temet/flow.toml");

pub const REVIEW: &str =
    include_str!("../../../../tests/fixtures/stage-files/review/.temet/flow.toml");

/// Role file `name` of the review fixture, with its path in that project.
pub fn role_file(name: &str) -> (String, String) {
    let path = Facts::default().agent_path(name);
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/stage-files/review")
        .join(&path);
    let text = std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    (path, text)
}

/// The review fixture's files, by path in its project.
pub fn review_files() -> Vec<(String, String)> {
    let mut files = vec![(FILE.to_string(), REVIEW.to_string())];
    files.push(role_file("vimes"));
    files.push(role_file("vetinari"));
    files
}

pub fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

pub fn six() -> IssueId {
    IssueId::new("ankh", "6")
}

pub fn read(files: &[(String, String)]) -> Event {
    Event::ProjectFileRead {
        project: ankh(),
        commit: "c0ffee11111111".into(),
        text: None,
        briefs: files.iter().cloned().collect(),
    }
}

pub fn format_file(project: &str, settings: &str) -> Event {
    Event::ProjectFileRead {
        project: ProjectId::new(project),
        commit: "decaf123456".into(),
        text: None,
        briefs: [(
            FILE.into(),
            format!("[project]\n{settings}\n[[stage]]\nname='land'\nmerge=true\n"),
        )]
        .into(),
    }
}

pub fn own() -> Vec<(String, String)> {
    vec![(FILE.to_string(), OWN.to_string())]
}

pub fn watch(files: Option<&[(String, String)]>) -> World {
    watch_in(files, Default::default())
}

pub fn watch_in(files: Option<&[(String, String)]>, kind: crate::model::FolderKind) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    if let Some(files) = files {
        w.apply(&read(files));
    }
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: "/srv/ankh/f1".into(),
        kind,
    });
    w
}

pub fn sync() -> Event {
    Event::IssueSynced {
        labels: None,
        issue: six(),
        title: "Ring the bell at midnight".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 6,
        from_outside: false,
        closed: false,
    }
}

pub fn started(effects: &[Effect]) -> Vec<Role> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartAgent { role, .. } => Some(*role),
            _ => None,
        })
        .collect()
}

pub fn runtime() -> crate::settings::Choice {
    crate::settings::Choice {
        key: "runtime".into(),
        allowed: vec!["hex".into(), "octavo".into()],
        default: Some("hex".into()),
        takes: [
            (
                "hex".into(),
                crate::settings::Takes {
                    models: vec!["sonnet".into(), "opus".into(), "haiku".into()],
                    efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
                    permissions: Vec::new(),
                },
            ),
            (
                "octavo".into(),
                crate::settings::Takes {
                    models: vec!["octavo-*".into()],
                    efforts: Vec::new(),
                    permissions: Vec::new(),
                },
            ),
        ]
        .into(),
        accounts: Vec::new(),
        resumes: Vec::new(),
    }
}

pub fn stage_agents(w: &mut World) {
    w.catalog.insert("runtime".into(), runtime());
    w.groups.get_mut(&GroupId::new("watch")).unwrap().agents =
        [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
            .into_iter()
            .map(|role| {
                (
                    role,
                    crate::model::AgentSpec {
                        id: "vimes".into(),
                        runtime: "hex".into(),
                        model: "sonnet".into(),
                        effort: Some("low".into()),
                        escalate_to: None,
                    },
                )
            })
            .collect();
}

pub fn two_seats(config: &str) -> World {
    use crate::model::{FlowState, ReviewState};
    let file = format!(
        "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'plan-review'\n{config}\nrounds = 2\n[[stage]]\nname = 'implement'\ncheckout = 'worktree'"
    );
    let mut w = watch(Some(&[(FILE.into(), file)]));
    stage_agents(&mut w);
    w.apply(&sync());
    let item = w.issues.get_mut(&six()).unwrap();
    item.stage = IssueStage::InReview { round: 1 };
    item.flow = Some(FlowState {
        stage: "plan-review".into(),
        generation: 2,
        review: Some(ReviewState {
            stage: "plan-review".into(),
            generation: 2,
            round: 1,
            pre_worktree: true,
            seats: vec!["plan-architect".into(), "plan-specialist".into()],
            ..Default::default()
        }),
        ..Default::default()
    });
    w
}

pub fn start_seat(w: &mut World, l: crate::launch::Launch, session_id: Option<String>) {
    w.apply(&seat_started(l, session_id));
}

pub fn seat_started(l: crate::launch::Launch, session_id: Option<String>) -> Event {
    Event::AgentStarted {
        agent: l.agent,
        group: l.group,
        role: Role::Reviewer,
        issue: Some(six()),
        machine: l.machine,
        folder: l.folder,
        fresh: None,
        secret_digest: None,
        runtime: l.brief.runtime,
        model: l.brief.model,
        effort: l.brief.effort,
        session_id,
        brief: None,
        base: None,
        issue_text: None,
    }
}

pub fn saved(id: &IssueId, stages: serde_json::Value, at_ms: u64) -> Event {
    let stages: Option<crate::model::WorkflowStages> = serde_json::from_value(stages).unwrap();
    assert!(
        stages.as_ref().is_none_or(|s| s.checked().is_some()),
        "{stages:?}"
    );
    Event::WorkflowSet {
        workflow: crate::model::IssueWorkflow {
            issue: id.clone(),
            stages,
            agents: Default::default(),
            agents_commit: None,
            at_ms,
            planned: false,
            runs: true,
            until: None,
        },
    }
}
