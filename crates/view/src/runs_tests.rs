//! `ankh-morpork/watch#12`, refined by vimes, worked by carrot, reviewed by angua
//! (REVISE in round 1, PASS in round 2), fixed between and merged.

pub use temet_work_world::fixture::runs::{ended, rows, setup, watch_12, world};

use crate::command::Commands as _;

use super::*;
use crate::event::Event;
use crate::model::Stage;
use crate::world::World;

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
