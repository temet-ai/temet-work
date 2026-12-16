use crate::effect::Effect;
use crate::event::Event;
use crate::event::Verdict;
use crate::ids::AgentId;
use crate::ids::DecisionId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Decision;
use crate::model::DecisionKind;
use crate::model::Plan;
use crate::model::Role;
use crate::model::Stage;
use crate::world::World;

pub fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn group(milestones: &[&str], refining_at_once: usize) -> Event {
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: milestones.iter().map(|m| MilestoneId::new(*m)).collect(),
        refining_at_once,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }
}

pub fn folder(id: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ProjectId::new("ankh"),
        machine: MachineId::new("morpork"),
        path: format!("/srv/ankh/{id}"),
        kind: Default::default(),
    }
}

pub fn sync(key: &str, milestone: &str, order: u64, deps: &[&str]) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("issue {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: deps.iter().map(|d| issue(d)).collect(),
        order,
        from_outside: false,
        closed: false,
    }
}

pub fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: issue(key),
        plan: Plan::default(),
    }
}

pub fn refiner(key: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: issue(key),
        folder: None,
    }
}

pub fn author(key: &str, folder: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: issue(key),
        folder: Some(FolderId::new(folder)),
    }
}

/// A world where issue 1 has a plan and an author working in folder `f1`.
pub fn working_on_one() -> World {
    let (world, _) = World::replay(&[
        group(&["m1"], 1),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        planned("1"),
    ]);
    world
}

pub fn stage(world: &World, key: &str) -> Stage {
    world.issues[&issue(key)].stage
}

pub fn run_world_case(name: &str, case: fn()) {
    if let Err(error) = std::panic::catch_unwind(case) {
        let message = error
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| error.downcast_ref::<&str>().copied())
            .unwrap_or("non-string panic");
        panic!("{name}: {message}");
    }
}

#[macro_export]
macro_rules! run_world_cases {
    ($($case:ident),+ $(,)?) => {
        $($crate::fixture::world::run_world_case(stringify!($case), $case);)+
    };
}

/// A world where issue 1 is with the arbiter after three review rounds, its
/// checks still running.
pub fn arbitrating() -> World {
    let mut w = working_on_one();
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    for round in 1..=3 {
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round,
            verdict: Verdict::Block { points: vec![] },
            failed: None,
            open: None,
        });
        if round < 3 {
            w.apply(&Event::PullRequestReady {
                issue: issue("1"),
                pull: None,
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            });
        }
    }
    w
}

/// The arbiter's ruling on issue 1.
pub fn ruling(approve: bool) -> Event {
    Event::DecisionMade {
        decision: Decision {
            id: DecisionId(1),
            issue: issue("1"),
            by: AgentId::new("arbiter-1"),
            kind: DecisionKind::Ruling { approve },
            question: "Must the fields be tested?".into(),
            options: vec!["merge".into(), "fix first".into()],
            chosen: usize::from(!approve),
            reason: "scope names every field".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    }
}

pub fn overturned(to: usize) -> Event {
    Event::DecisionOverturned {
        decision: DecisionId(1),
        to,
        reason: "the fields are tested elsewhere".into(),
        by: "person".into(),
    }
}

pub fn started(agent: &str, role: Role, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

pub fn ended(agent: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state: crate::model::AgentState::Ended,
        lost: false,
    }
}

pub fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

pub fn on_watch_12(event: Event) -> Event {
    match event {
        Event::AgentStarted {
            agent,
            group,
            role,
            machine,
            folder,
            secret_digest,
            runtime,
            model,
            session_id,
            ..
        } => Event::AgentStarted {
            fresh: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent,
            group,
            role,
            issue: Some(watch_12()),
            machine,
            folder,
            secret_digest,
            runtime,
            model,
            session_id,
        },
        other => other,
    }
}

/// A world where author-1 works on watch#12, in folder w1 of the project watch,
/// whose code is ankh-morpork/watch.
pub fn watch_12_working() -> World {
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: pid("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![pid("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: pid("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: watch_12(),
            plan: Plan::default(),
        },
        on_watch_12(started("author-1", Role::Author, "12")),
    ] {
        w.apply(&event);
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::Working);
    w
}

/// Passes the checks of round `round` of watch#12, then approves it.
pub fn approve_12(w: &mut World, round: u8) -> Vec<Effect> {
    let mut effects = w.apply(&passed_12());
    effects.extend(w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    }));
    effects
}

/// CI passed on watch#12's change.
pub fn passed_12() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    }
}

/// The text the running reviewer of `issue` is sent for review round `round`,
/// as the runner makes it, and the brief of a reviewer newly launched on it.
pub fn told_a_reviewer(w: &World, issue: &IssueId, round: u8) -> [String; 2] {
    let i = &w.issues[issue];
    let again = crate::brief::next_round(i, round, &w.pulled(i), &[]);
    [again, launched_task(w, Role::Reviewer, issue)]
}

pub fn launched_task(w: &World, role: Role, issue: &IssueId) -> String {
    w.launch(&GroupId::new("watch"), role, issue, None)
        .expect("launch")
        .brief
        .task
}

/// World `working_on_one` with issue 1's pull request 57 in review round 1,
/// its CI running and no reviewer started.
pub fn ci_running() -> World {
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w
}

/// World `ci_running` with CI passed and reviewer-1 started on round 1.
pub fn in_review() -> World {
    let mut w = ci_running();
    w.apply(&checks(true));
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    w
}

/// The review's verdict on issue 1.
pub fn verdict(round: u8, verdict: Verdict) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round,
        verdict,
        failed: None,
        open: None,
    }
}

pub fn checks(passed: bool) -> Event {
    Event::ChecksFinished {
        issue: issue("1"),
        passed,
        failing: vec![],
        on_main: Vec::new(),
    }
}

pub fn waited_on(w: &World, agent: &str) -> bool {
    w.waiting_on(&w.agents[&AgentId::new(agent)])
}

pub fn pull_ready() -> Event {
    Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

pub fn block(round: u8) -> Event {
    verdict(round, Verdict::Block { points: vec![] })
}

pub fn starts_an_arbiter(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        )
    })
}

pub fn stop(agent: &str) -> Effect {
    Effect::StopAgent {
        agent: AgentId::new(agent),
    }
}

/// An area `sc` of projects `ui` and `api`, its issues from its own tracker, a
/// folder in each project, and a group that takes the whole area.
pub fn area_world() -> World {
    World::replay(&area_events()).0
}

pub fn area_events() -> Vec<Event> {
    vec![
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![ProjectId::new("ui"), ProjectId::new("api")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        Event::ProjectAdded {
            project: ProjectId::new("ui"),
            tracker: String::new(),
            name: "group/ui".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectAdded {
            project: ProjectId::new("api"),
            tracker: String::new(),
            name: "group/api".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("ui-1"),
            project: ProjectId::new("ui"),
            machine: MachineId::new("morpork"),
            path: "/srv/ui-1".into(),
            kind: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("api-1"),
            project: ProjectId::new("api"),
            machine: MachineId::new("morpork"),
            path: "/srv/api-1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![],
            areas: vec![ProjectId::new("guild")],
            milestones: vec![],
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]
}

pub fn area_issue(source: &str, key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(source, key),
        title: format!("{source} {key}"),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    }
}

pub fn pid(s: &str) -> ProjectId {
    ProjectId::new(s)
}

pub fn two_repo_plan() -> Plan {
    Plan {
        repos: vec![pid("ui"), pid("api")],
        settings: Default::default(),
        checks: vec![],
        ..Default::default()
    }
}

pub fn gld() -> IssueId {
    IssueId::new("guild", "GLD-12")
}

/// The area world with GLD-12 planned for [ui, api]; folders as `area_world` has.
pub fn two_repos_planned() -> World {
    let mut w = area_world();
    w.apply(&area_issue("guild", "GLD-12"));
    w
}

pub fn plan_two(w: &mut World) -> Vec<Effect> {
    w.apply(&Event::PlanWritten {
        issue: gld(),
        plan: two_repo_plan(),
    })
}

pub fn ready_both(w: &mut World) -> Vec<Effect> {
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
    })
}

pub fn merged(w: &mut World, repo: &str) -> Vec<Effect> {
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: Some(pid(repo)),
    })
}

/// GLD-12 in the merging stage with both pull requests on record.
pub fn merging_two() -> World {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(w.issues[&gld()].stage, Stage::Merging);
    w
}
