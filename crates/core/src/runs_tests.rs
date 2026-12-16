//! `ankh-morpork/watch#12`, refined by vimes, worked by carrot, reviewed by angua
//! (REVISE in round 1, PASS in round 2), fixed between and merged.

use crate::command::Commands as _;

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::{FolderId, GroupId, MachineId};
use crate::model::{Plan, Role, Stage};
use crate::world::World;

pub(crate) fn watch_12() -> crate::ids::IssueId {
    crate::ids::IssueId::new("watch", "12")
}

pub(crate) fn start(id: &str, role: Role, machine: &str, model: &str) -> Event {
    start_on(&watch_12(), id, role, machine, model)
}

pub(crate) fn start_on(
    issue: &crate::ids::IssueId,
    id: &str,
    role: Role,
    machine: &str,
    model: &str,
) -> Event {
    Event::AgentStarted {
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new(machine),
        folder: (role == Role::Author).then(|| FolderId::new("w1")),
        fresh: Some(crate::launch::Fresh::FirstOfRole),
        secret_digest: None,
        runtime: Some("golem".into()),
        model: Some(model.into()),
        session_id: None,
        effort: Some("high".into()),
        brief: None,
        base: None,
        issue_text: None,
    }
}

fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(id),
        state: AgentState::Ended,
        lost: false,
    }
}

fn ready() -> Event {
    Event::PullRequestReady {
        issue: watch_12(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

fn checks() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

fn reviewed(round: u8, verdict: Verdict) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict,
        failed: None,
        open: None,
    }
}

fn setup() -> [Event; 4] {
    [
        Event::ProjectAdded {
            project: crate::ids::ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/watch".into()),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![crate::ids::ProjectId::new("watch")],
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
            project: crate::ids::ProjectId::new("watch"),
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
    ]
}

pub(crate) fn world() -> World {
    World::replay(&setup()).0
}

#[path = "loop_steps_tests.rs"]
mod loop_steps;

pub(crate) fn rows() -> Vec<(u64, Event)> {
    vec![
        (1_000, start("vimes", Role::Refiner, "ankh", "opus")),
        (
            2_000,
            Event::PlanWritten {
                issue: watch_12(),
                plan: Plan::default(),
            },
        ),
        (2_100, ended("vimes")),
        (3_000, start("carrot", Role::Author, "morpork", "sonnet")),
        (4_000, ready()),
        (4_100, checks()),
        (4_200, start("angua", Role::Reviewer, "ankh", "opus")),
        (
            5_000,
            reviewed(
                1,
                Verdict::Block {
                    points: vec!["The rota omits Sam Vimes".into()],
                },
            ),
        ),
        (5_100, ended("angua")),
        (6_000, ready()),
        (6_100, checks()),
        (6_200, start("angua-2", Role::Reviewer, "ankh", "opus")),
        (7_000, reviewed(2, Verdict::Approve)),
        (7_100, ended("angua-2")),
        (
            8_000,
            Event::Merged {
                snapshot: None,
                commit: None,
                issue: watch_12(),
                repo: None,
            },
        ),
        (8_100, ended("carrot")),
    ]
}

#[test]
fn an_issues_place_is_its_flow_stage_and_round() {
    use crate::flow::{FLOW_SETTING, Kind};
    use crate::settings::{Scope, Value};

    let issue = watch_12();
    let custom = r#"
        [[stage]]
        name = "design"
        [[stage]]
        name = "build"
        checkout = "worktree"
        [[stage]]
        name = "check"
        reviewers = ["watch"]
        [[stage]]
        name = "ship"
        merge = "squash"
    "#;
    for (setting, [plan, author, review, merge]) in [
        (None, ["plan", "implement", "review", "merge"]),
        (Some(custom), ["design", "build", "check", "ship"]),
    ] {
        let [project, group, folder, mut sync] = setup();
        let milestone = crate::ids::MilestoneId::new("Hogswatch");
        if let Event::IssueSynced { milestone: own, .. } = &mut sync {
            *own = Some(milestone.clone());
        }
        let mut log = vec![(0, project), (0, group)];
        if let Some(flow) = setting {
            log.push((
                0,
                Event::SettingSet {
                    scope: Scope::Project(issue.project.clone()),
                    role: None,
                    key: FLOW_SETTING.into(),
                    value: Value::Text(flow.into()),
                    by: "person".into(),
                },
            ));
        }
        log.push((0, sync));
        log.extend(rows());
        log.push((2_500, folder));
        log.sort_by_key(|(at, _)| *at);
        let mut live = World::default();
        let mut replay = World::default();
        let mut places = Vec::new();
        for (at, event) in &log {
            live.apply_at(*at, event);
            replay.replay_event_at(*at, event);
            let Some(i) = live.issues.get(&issue) else {
                continue;
            };
            let place = live.place(i);
            assert_eq!(
                place,
                replay.place(&replay.issues[&issue]),
                "{plan}: {event:?}"
            );
            if let Some(p) = place {
                let view = crate::View::new(&live, &Default::default());
                let shown = &view.issues[0];
                assert_eq!(shown.stage, p.stage, "{plan}: {event:?}");
                assert_eq!(shown.loop_word, i.stage.into(), "{plan}: {event:?}");
                if i.stage == Stage::Working {
                    assert!(
                        shown.moves.contains(&plan.to_string())
                            && shown.moves.contains(&review.to_string())
                    );
                    assert!(!shown.moves.contains(&author.to_string()));
                    assert_eq!(shown.stage_text, format!("{author}, round 1"), "{plan}");
                    let back = crate::Command::Move {
                        guard: crate::version::Guard::FORCE,
                        issue: issue.clone(),
                        stage: plan.into(),
                    };
                    assert!(
                        matches!(live.check(None, &back),Ok(Some(Event::StageMoved{change,..})) if change.target == plan)
                    );
                }
                places.push((p.stage, p.kind, p.round, p.waiting));
            } else {
                assert_eq!(i.stage, Stage::Done, "{plan}: {event:?}");
            }
        }
        places.dedup();
        assert_eq!(
            places,
            [
                (plan.into(), Kind::Session, 1, false),
                (author.into(), Kind::Session, 1, true),
                (author.into(), Kind::Session, 1, false),
                (review.into(), Kind::Review, 1, false),
                (author.into(), Kind::Session, 2, false),
                (review.into(), Kind::Review, 2, false),
                (merge.into(), Kind::Merge, 1, false),
            ],
            "{plan}"
        );
        let run = crate::Command::RunMilestone {
            guard: crate::version::Guard::FORCE,
            project: issue.project.clone(),
            milestone: milestone.clone(),
            until: Some(review.into()),
            at_ms: Some(10_000),
        };
        assert_eq!(
            live.check(None, &run),
            Ok(Some(Event::MilestoneActionSet {
                project: issue.project.clone(),
                milestone,
                action: crate::milestone_run::Action::Run,
                until: None,
                until_stage: Some(review.into()),
                at_ms: 10_000,
            })),
            "{plan}"
        );
        let steps = live.steps_of(Some(&issue), None, false);
        assert_eq!(
            steps.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(),
            [plan, author, review, author, review, merge],
            "{plan}"
        );
        assert_eq!(steps, replay.steps_of(Some(&issue), None, false), "{plan}");
    }
}

type Seen<'a> = (
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    u64,
    Option<u64>,
    u8,
);

#[test]
fn an_issue_refined_worked_reviewed_twice_fixed_and_merged_lists_each_stage_and_follows_the_world()
{
    let rows = rows();
    let stages = runs(&rows);
    let mut closed = world().replay_at(rows.iter().map(|(at, e)| (*at, e))).0;
    closed.readers = Some("/srv/readers".into());
    let id = watch_12();
    let before = closed.issues[&id].clone();
    assert!(before.has_merged && before.closed_by_loop && before.measured.is_some());
    assert!(!before.outcomes.is_empty());
    assert_eq!(before.reviews.len(), 2);
    assert!(before.reviews.iter().all(|r| r.outcome.is_some()));
    let preserved = |w: &World| {
        let i = &w.issues[&id];
        assert!(i.has_merged && i.closed_by_loop);
        assert_eq!(i.stage, Stage::Done);
        assert_eq!(i.merged, before.merged);
        assert_eq!(i.measured, before.measured);
        assert_eq!(i.outcomes, before.outcomes);
        assert_eq!(i.reviews, before.reviews);
        assert_eq!(i.flow, before.flow);
    };
    let mut later = rows.clone();
    for n in 1..=3 {
        let at = 1_000_000 + n * 100;
        let event = closed
            .events(None, &crate::world::tests::named(&closed, &id, "plan"))
            .unwrap()
            .remove(0);
        closed.apply_at(at, &event);
        later.push((at, event));
        let launch = closed.launch_discussion(&id, n).unwrap();
        assert!(launch.execution.is_none());
        assert!(closed.launch_wait(&launch, "golem", at).is_none());
        let agent = launch.agent;
        for event in [
            start(&agent.0, Role::Refiner, "local", "hex"),
            Event::AgentByPerson {
                agent: agent.clone(),
            },
            Event::LaunchPending {
                agent: agent.clone(),
            },
            Event::LaunchSettled {
                agent: agent.clone(),
                up: true,
            },
            ended(&agent.0),
        ] {
            closed.apply_at(at + 1, &event);
            later.push((at + 1, event));
            preserved(&closed);
        }
    }
    let replay = world().replay_at(later.iter().map(|(at, e)| (*at, e))).0;
    let loaded = World::from_loaded(replay.objects(), Default::default());
    for mut w in [closed, replay, loaded] {
        preserved(&w);
        w.readers = Some("/srv/readers".into());
        let event = w
            .events(None, &crate::world::tests::named(&w, &id, "plan"))
            .unwrap()
            .remove(0);
        w.apply_at(1_000_400, &event);
        let launch = w.launch_discussion(&id, 4).unwrap();
        let wait = w.launch_wait(&launch, "golem", 1_000_400).unwrap();
        assert_eq!(wait.until_ms, Some(1_900_101));
        assert!(w.launch_wait(&launch, "golem", 1_900_101).is_none());
    }
    assert_eq!(runs(&later), stages);
    let seen: Vec<(Stage, Vec<Seen>)> = stages
        .iter()
        .map(|s| {
            let runs = s
                .runs
                .iter()
                .map(|r| {
                    (
                        r.agent.as_ref().map_or("", |a| a.0.as_str()),
                        r.machine.as_ref().map(|m| m.0.as_str()),
                        r.model.as_deref(),
                        r.started_ms,
                        r.ended_ms,
                        r.round,
                    )
                })
                .collect();
            (s.stage, runs)
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                Stage::Refining,
                vec![("vimes", Some("ankh"), Some("opus"), 1_000, Some(2_100), 0)]
            ),
            (
                Stage::Working,
                vec![(
                    "carrot",
                    Some("morpork"),
                    Some("sonnet"),
                    3_000,
                    Some(4_000),
                    0
                )]
            ),
            (
                Stage::Fixing { round: 1 },
                vec![(
                    "carrot",
                    Some("morpork"),
                    Some("sonnet"),
                    5_000,
                    Some(6_000),
                    1
                )]
            ),
            (
                Stage::InReview { round: 2 },
                vec![
                    ("angua", Some("ankh"), Some("opus"), 4_200, Some(5_000), 1),
                    ("angua-2", Some("ankh"), Some("opus"), 6_200, Some(7_000), 2),
                ]
            ),
            (
                Stage::Merging,
                vec![("", None, None, 7_000, Some(8_000), 0)]
            ),
        ]
    );
    for stage in &stages {
        for run in &stage.runs {
            if stage.stage != Stage::Merging {
                assert!(run.role.is_some());
                assert_eq!(run.runtime.as_deref(), Some("golem"));
                assert_eq!(run.effort.as_deref(), Some("high"));
            }
        }
    }
    let review = &stages[3].runs;
    assert_eq!(review[0].verdict, Some(RunVerdict::Revise));
    assert_eq!(review[1].verdict, Some(RunVerdict::Approve));
    assert!(
        stages
            .iter()
            .flat_map(|s| &s.runs)
            .all(|r| r.end == RunEnd::Finished)
    );

    let mut world = self::world();
    let mut fold = Fold::default();
    for (at, event) in &rows {
        world.apply_at(*at, event);
        fold.apply(*at, event);
        let kept = world.issues[&watch_12()].stage;
        assert_eq!(fold.stage(), kept, "after {event:?}");
    }
    assert_eq!(fold.stage(), Stage::Done);

    let continued: Vec<_> = rows
        .into_iter()
        .filter(|(at, _)| ![5_100, 6_200, 7_100].contains(at))
        .collect();
    let stages = runs(&continued);
    let review = &stages
        .iter()
        .find(|s| matches!(s.stage, Stage::InReview { .. }))
        .expect("review")
        .runs;
    assert_eq!(
        review.len(),
        2,
        "a continuing reviewer has a run for each round"
    );
    assert_eq!(review[1].agent, Some(AgentId::new("angua")));
    assert_eq!(
        review[1].started_ms, 6_100,
        "passed checks resume the reviewer"
    );
    assert_eq!(review[1].ended_ms, Some(7_000));
    assert_eq!(review[1].verdict, Some(RunVerdict::Approve));
    let mut world = self::world();
    let mut fold = Fold::default();
    for (at, event) in &continued {
        world.apply_at(*at, event);
        fold.apply(*at, event);
        assert_eq!(
            fold.stage(),
            world.issues[&watch_12()].stage,
            "after {event:?}"
        );
    }
}

#[test]
fn the_events_runs_reads_are_the_kinds_it_names_and_an_agent_change_only_where_it_ends() {
    let working = Event::AgentChanged {
        agent: AgentId::new("carrot"),
        state: AgentState::Working {
            doing: "Counting the rota".into(),
        },
        lost: false,
    };
    assert!(is_read(&ended("carrot")) && !is_read(&working));
    assert!(KINDS.iter().all(|k| Event::KINDS.contains(k)));
    let reply = crate::Reply::Runs {
        issue: watch_12(),
        stages: world()
            .replay_at(rows()[..3].iter().map(|(at, e)| (*at, e)))
            .0
            .runs_of(&watch_12()),
    };
    let line = serde_json::to_string(&reply).expect("json");
    let documented = include_str!("../../../docs/commands.md")
        .lines()
        .find(|l| l.starts_with(r#"{"reply":"runs""#))
        .expect("the documented line");
    assert_eq!(line, documented);
    assert_eq!(
        serde_json::from_str::<crate::Reply>(&line).expect("a reply"),
        reply
    );
}
