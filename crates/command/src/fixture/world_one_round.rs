use crate::command::Commands as _;
use crate::fixture::tell::in_review;
use crate::fixture::tell::started;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::fixture::tell::agent;
use temet_work_model::fixture::tell::watch_12;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::world::LOCAL;
use temet_work_world::world::World;

pub const LAMP: &str = "the lamp at the Watch House stays dark: the dusk test fails";

pub const BELL: &str = "the bell is rung by hand";

pub fn block(w: &mut World, failed: Option<Vec<usize>>) -> Vec<Effect> {
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec![LAMP.into(), BELL.into()],
        },
        failed,
        open: None,
    })
}

pub fn under_new_rules() -> World {
    let (mut w, _) = in_review();
    w.apply(&Event::LoopRulesChanged);
    w
}

pub fn arbitrating() -> World {
    let mut w = under_new_rules();
    block(&mut w, Some(vec![1]));
    w.apply(&started("arbiter-1", Role::Arbiter));
    w
}

pub fn rule(w: &mut World, reason: &str) -> (Vec<Event>, Vec<Effect>) {
    let command = Command::Rule {
        issue: watch_12(),
        approve: false,
        reason: reason.into(),
        question: None,
    };
    let events = w
        .events(Some(&agent("arbiter-1")), &command)
        .expect("ruled");
    let effects = events.iter().flat_map(|e| w.apply(e)).collect();
    (events, effects)
}

pub fn starts_a_reviewer(e: &Effect) -> bool {
    matches!(
        e,
        Effect::StartReview { .. }
            | Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
    )
}

pub fn flow_world(flow_toml: &str) -> (World, Vec<Event>) {
    let mut w = World {
        readers: Some(std::path::PathBuf::from("/srv/readers")),
        ..Default::default()
    };
    let mut log = Vec::new();
    let briefs: std::collections::BTreeMap<String, String> = [
        (crate::flow::FILE.to_string(), flow_toml.to_string()),
        (
            crate::flow::default_facts().agent_path("vimes"),
            "You are Sam Vimes. Check fit.".to_string(),
        ),
        (
            crate::flow::default_facts().agent_path("vetinari"),
            "You are Vetinari. Check done-when.".to_string(),
        ),
    ]
    .into();
    let init = [
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectFileRead {
            project: ProjectId::new("watch"),
            commit: "c0ffee12".into(),
            text: None,
            briefs,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            path: "/srv/watch/f1".into(),
            kind: Default::default(),
        },
        Event::LoopRulesChanged,
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "Keep the watch lamp lit".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 12,
            from_outside: false,
            closed: false,
        },
    ];
    for e in init {
        w.apply(&e);
        log.push(e);
    }
    (w, log)
}

pub fn push_event(w: &mut World, log: &mut Vec<Event>, e: Event) -> Vec<Effect> {
    let effects = w.apply(&e);
    log.push(e);
    effects
}

pub fn run_cmd(w: &mut World, log: &mut Vec<Event>, by: &AgentId, cmd: &Command) -> Vec<Effect> {
    let events = w
        .events(Some(by), cmd)
        .unwrap_or_else(|e| panic!("{by} refused on {cmd:?}: {e}"));
    events
        .into_iter()
        .flat_map(|e| push_event(w, log, e))
        .collect()
}

pub fn start_role(
    w: &mut World,
    log: &mut Vec<Event>,
    role: Role,
    folder: Option<&str>,
) -> (AgentId, crate::launch::Launch) {
    let folder_id = folder.map(FolderId::new);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            role,
            &watch_12(),
            folder_id.as_ref(),
        )
        .expect("launch");
    let id = launch.agent.clone();
    push_event(
        w,
        log,
        Event::AgentStarted {
            agent: id.clone(),
            group: GroupId::new("watch"),
            role,
            issue: Some(watch_12()),
            machine: launch.machine.clone(),
            folder: folder_id,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: None,
            brief: None,
            base: None,
            issue_text: None,
        },
    );
    (id, launch)
}

pub fn write_plan_with_result(
    w: &mut World,
    log: &mut Vec<Event>,
    refiner: &AgentId,
    note_id: &str,
    note_text: &str,
) -> Vec<Effect> {
    run_cmd(
        w,
        log,
        refiner,
        &Command::Note {
            issue: watch_12(),
            id: note_id.into(),
            kind: "result".into(),
            text: note_text.into(),
            replaces: None,
            step: None,
        },
    );
    run_cmd(
        w,
        log,
        refiner,
        &Command::Plan {
            issue: watch_12(),
            plan: Plan {
                checks: vec![crate::model::Check {
                    done_when: "the lamp lights at dusk".into(),
                    proven_by: "cargo test lamp_dusk".into(),
                    state: None,
                }],
                ..Plan::default()
            },
        },
    )
}
