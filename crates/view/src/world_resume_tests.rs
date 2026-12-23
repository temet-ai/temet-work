//! Resuming the session of an agent whose program was lost: the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

pub(crate) use temet_work_world::fixture::world_resume::{
    SESSION, agent, author, ended, lost, planned, resumed, rota12,
};

use crate::command::Commands as _;

use super::*;
use crate::ids::{FolderId, MachineId, ProjectId};
use crate::model::Stage;
use crate::settings::{Scope, Value};

#[test]
fn resumed_authors_count_toward_the_lost_limit_and_a_resume_survives_a_replay() {
    a_resume_and_a_found_session_id_survive_a_replay();
}

fn a_resume_and_a_found_session_id_survive_a_replay() {
    let events = [
        author("author-1", None, Some(SESSION)),
        lost("author-1"),
        author("author-2", None, Some("f-2")),
        resumed("author-2", "author-1"),
        author("author-3", None, None),
        Event::SessionNotResumed {
            agent: agent("author-3"),
            from: agent("author-2"),
            why: "the session was missing".into(),
        },
        Event::SessionFound {
            agent: agent("author-3"),
            session_id: "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55".into(),
        },
        Event::SessionFound {
            agent: agent("author-3"),
            session_id: "0000-later".into(),
        },
    ];
    let mut w = planned();
    for e in &events {
        w.apply(e);
    }
    let text: Vec<String> = events
        .iter()
        .map(|e| serde_json::to_string(e).expect("written"))
        .collect();
    let mut again = planned();
    for line in &text {
        again.apply(&serde_json::from_str::<Event>(line).expect("read"));
    }
    assert_eq!(again.agents, w.agents);
    assert_eq!(again.steps, w.steps);
    let steps = again.steps_of(Some(&rota12()), None, false);
    assert_eq!(steps[0].result, Some(crate::model::StepResult::Lost(())));
    assert_eq!(
        steps[1].result,
        Some(crate::model::StepResult::Replaced(agent("author-3")))
    );
    assert_eq!(steps[1].session.as_deref(), Some(SESSION));
    assert_eq!(
        steps[2].session,
        again.agents[&agent("author-3")].session_id
    );
    assert_eq!(
        steps[2].by_loop.as_ref().unwrap().start,
        crate::model::StepStart::NotResumed {
            from: agent("author-2"),
            why: "the session was missing".into(),
        }
    );
    let a2 = &again.agents[&agent("author-2")];
    assert_eq!(a2.resumed_from, Some(agent("author-1")));
    assert_eq!(a2.session_id.as_deref(), Some(SESSION));
    assert_eq!(
        crate::text::placed(a2),
        " on ankh-morpork/watch#12, resumed from author-1"
    );
    assert_eq!(
        again.agents[&agent("author-3")].session_id.as_deref(),
        Some("019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55"),
        "the first id found stays"
    );
}

#[test]
fn a_step_that_continued_another_stage_says_so_in_the_view_and_the_thread() {
    let project = ProjectId::new("ankh-morpork/watch");
    let flow = "[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n\
                continues='plan'\n[[stage]]\nname='land'\nmerge=true\n";
    let mut w = World::default();
    let set = [
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::ProjectFileRead {
            project,
            commit: "c0ffee1".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), flow.into())].into(),
        },
    ];
    let rota = temet_work_world::fixture::world_resume::rota_events();
    for e in set.iter().chain(&rota) {
        w.apply(e);
    }
    let mut planner = author("refiner-1", None, Some(SESSION));
    if let Event::AgentStarted { role, folder, .. } = &mut planner {
        *role = crate::model::Role::Refiner;
        *folder = None;
    }
    let stage = |id: &str, stage: &str| Event::AgentStage {
        location: None,
        agent: agent(id),
        stage: stage.into(),
        execution: 1,
        seat: None,
    };
    let carried_on = resumed("author-1", "refiner-1");
    for e in [
        planner,
        stage("refiner-1", "plan"),
        ended("refiner-1"),
        author("author-1", None, Some("f-2")),
        stage("author-1", "implement"),
        carried_on.clone(),
    ] {
        w.apply(&e);
    }
    let from = |w: &World| {
        let view = crate::View::new(w, &Default::default());
        let issue = view
            .issues
            .into_iter()
            .find(|i| i.id == "ankh-morpork/watch#12");
        let issue = issue.expect("the issue");
        let rows = issue.stages.into_iter();
        let from = rows.filter_map(|r| Some((r.stage, r.continued_from?)));
        (issue.stage_text, from.collect::<Vec<_>>())
    };
    let (text, rows) = from(&w);
    assert!(
        text.ends_with("implement, round 1, continued from plan"),
        "{text}"
    );
    assert_eq!(rows, [("implement".to_string(), "plan".to_string())]);
    let thread = crate::text::timeline_page(&rota12(), &[(1, &carried_on)], None);
    assert!(thread.contains("author-1 from refiner-1"), "{thread}");

    w.apply(&lost("author-1"));
    w.apply(&author("author-2", None, Some("f-3")));
    w.apply(&stage("author-2", "implement"));
    let (text, rows) = from(&w);
    assert!(!text.contains("continued"), "a new session: {text}");
    assert_eq!(rows, []);
}

#[test]
fn agent_resume_view_and_point_resume_share_the_guard() {
    let mut w = planned();
    let id = agent("carrot");
    w.apply_at(1, &author("carrot", None, Some(SESSION)));
    let view = |w: &World| {
        crate::View::new(w, &Default::default())
            .agents
            .into_iter()
            .find(|a| a.id == id)
            .unwrap()
    };
    assert!(!view(&w).may_resume);
    w.apply_at(9, &ended("carrot"));
    assert!(view(&w).may_resume);
    let step = w
        .steps
        .values()
        .find(|s| s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(&id))
        .unwrap()
        .step;
    let point = format!("{step}-{}", "a".repeat(64));
    let cmd = crate::Command::ResumeAgent {
        agent: id.clone(),
        at: Some(point.clone()),
    };
    let machine = w.agents[&id].machine.clone();
    w.slots
        .insert(machine.clone(), crate::machine::Limits::sessions(Some(0)));
    let blocked = view(&w);
    assert!(!blocked.may_resume);
    assert_eq!(
        blocked.resume_reason,
        Some(w.events(None, &cmd).unwrap_err())
    );
    assert!(
        blocked
            .resume_reason
            .unwrap()
            .contains("no free session slot")
    );
    w.slots.remove(&machine);
    let mut routed = w.clone();
    routed.apply(&Event::MachineListed {
        machine: routed.here().clone(),
        listing: Box::new(crate::listing::Listing {
            routes: vec![crate::route::Route {
                id: "nights".into(),
                agents: vec![crate::model::AgentSpec {
                    id: "cheery".into(),
                    runtime: "beta".into(),
                    model: "beta-1".into(),
                    effort: None,
                    escalate_to: None,
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    let why = "route nights lists no agent that runs alpha";
    assert_eq!(view(&routed).resume_reason.as_deref(), Some(why));
    assert_eq!(routed.events(None, &cmd).unwrap_err(), why);
    let events = w.events(None, &cmd).unwrap();
    assert_eq!(
        w.apply(&events[0]),
        [Effect::ResumeAgent {
            agent: id.clone(),
            at: Some(point)
        }]
    );
    let bare = crate::Command::ResumeAgent {
        agent: id.clone(),
        at: None,
    };
    let json = serde_json::to_value(&bare).unwrap();
    assert!(json.get("at").is_none());
    assert_eq!(
        serde_json::from_value::<crate::Command>(json).unwrap(),
        bare
    );
    w.held = true;
    assert!(!view(&w).may_resume);
    w.held = false;
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("w1"),
    });
    let a = view(&w);
    assert_eq!(w.events(None, &cmd).unwrap_err(), "its folder is gone");
    let mut json = serde_json::to_value(&a).unwrap();
    let mut snapshot = json.clone();
    snapshot.as_object_mut().unwrap().retain(|key, _| {
        matches!(
            key.as_str(),
            "id" | "state" | "may_resume" | "resume_reason" | "terminal"
        )
    });
    assert_eq!(
        snapshot,
        serde_json::json!({
            "id": "carrot",
            "state": "ended",
            "may_resume": false,
            "resume_reason": "its folder is gone"
        })
    );
    for key in ["may_resume", "resume_reason", "terminal"] {
        json.as_object_mut().unwrap().remove(key);
    }
    let old: crate::view::Agent = serde_json::from_value(json).unwrap();
    assert!(!old.may_resume && old.resume_reason.is_none() && old.terminal.is_none());
}

/// A world of one project with its own stage file, a readers' folder and a session limit:
/// `ended` ended reviewers spread over `open` issues in review, and `closed` done issues.
fn staffed(ended: usize, open: usize, closed: usize) -> World {
    let mut w = planned();
    let project = ProjectId::new("ankh-morpork/watch");
    w.apply(&Event::SettingSet {
        scope: Scope::Project(project),
        role: None,
        key: crate::flow::FLOW_SETTING.into(),
        value: Value::Text(crate::flow::DEFAULT_FLOW.into()),
        by: "person".into(),
    });
    w.readers = Some("/srv/readers".into());
    let local = MachineId::new(LOCAL);
    let folder = w.folders.get_mut(&FolderId::new("w1")).unwrap();
    folder.machine = local.clone();
    folder.kind = crate::model::FolderKind::Main;
    w.slots
        .insert(local.clone(), crate::machine::Limits::sessions(Some(9)));
    w.apply(&author("carrot", None, Some(SESSION)));
    w.apply(&self::ended("carrot"));
    let issue = w.issues[&rota12()].clone();
    for n in 0..open + closed {
        let mut i = issue.clone();
        i.id = IssueId::new("ankh-morpork/watch", format!("{}", 100 + n));
        i.folder = None;
        i.stage = match n % 4 {
            _ if n >= open => Stage::Done,
            0 => Stage::InReview { round: 1 },
            1 => Stage::Ready,
            2 => Stage::Working,
            _ => Stage::Refining,
        };
        w.issues.insert(i.id.clone(), i);
    }
    let old = w.agents[&agent("carrot")].clone();
    for n in 0..ended {
        let mut a = old.clone();
        a.id = agent(&format!("reviewer-{n:05}"));
        a.role = Role::Reviewer;
        a.issue = Some(IssueId::new(
            "ankh-morpork/watch",
            format!("{}", 100 + n % open),
        ));
        a.machine = local.clone();
        a.folder = None;
        a.location = None;
        a.started += n as u64;
        w.agents.insert(a.id.clone(), a);
    }
    w
}

#[test]
fn a_view_parses_flows_and_counts_slots_as_often_for_thousands_of_ended_agents_as_for_a_few() {
    let counts = |w: &World| {
        crate::flow::PARSES.set(0);
        crate::capacity::SCANS.set(0);
        let view = crate::View::new(w, &Default::default());
        let built = (crate::flow::PARSES.get(), crate::capacity::SCANS.get());
        crate::follow::Snapshot::for_followers(&view, w, 1);
        let followed = (crate::flow::PARSES.get(), crate::capacity::SCANS.get());
        assert_eq!(view.agents.len(), w.agents.len());
        (built, followed)
    };
    let few = counts(&staffed(8, 4, 4));
    let many = counts(&staffed(3000, 40, 40));
    assert_eq!(
        many, few,
        "flow parses and slot scans, by view and by snapshot"
    );
}

#[test]
fn a_view_of_mixed_agents_gives_the_answers_worked_out_for_each_alone() {
    let mut w = staffed(6, 4, 1);
    let podium = MachineId::new("pseudopolis");
    w.slots
        .insert(podium.clone(), crate::machine::Limits::sessions(Some(0)));
    let mut far = w.folders[&FolderId::new("w1")].clone();
    far.id = FolderId::new("w2");
    far.machine = podium.clone();
    w.folders.insert(far.id.clone(), far);
    let reviewer = |n: usize| agent(&format!("reviewer-{n:05}"));
    w.agents.get_mut(&reviewer(1)).unwrap().machine = podium;
    w.agents.get_mut(&reviewer(3)).unwrap().session_id = None;
    w.agents.get_mut(&reviewer(5)).unwrap().folder = Some(FolderId::new("lost"));
    let mut live = w.agents[&reviewer(2)].clone();
    live.id = agent("vimes");
    live.role = Role::Refiner;
    live.discussion = Some(Default::default());
    live.state = crate::model::AgentState::Idle;
    w.agents.insert(live.id.clone(), live);

    let view = crate::View::new(&w, &Default::default());
    let reasons: Vec<_> = view
        .agents
        .iter()
        .map(|a| (a.id.0.as_str(), a.resume_reason.as_deref()))
        .collect();
    assert_eq!(
        reasons,
        [
            ("carrot", Some("carrot's folder w1 is unavailable")),
            (
                "reviewer-00000",
                Some("reviewer-00004 ran later as reviewer; only its session can be resumed")
            ),
            (
                "reviewer-00001",
                Some("no free session slot on pseudopolis")
            ),
            ("reviewer-00002", Some("a discussion is pending or live")),
            (
                "reviewer-00003",
                Some("reviewer-00003's session id is unknown")
            ),
            ("reviewer-00004", None),
            ("reviewer-00005", Some("its folder is gone")),
            ("vimes", Some("start a fresh discussion by stage")),
        ]
    );
    for a in &view.agents {
        let alone = w.may_resume(&a.id, &w.roster()).err();
        assert_eq!(a.resume_reason, alone, "{}", a.id);
    }
    for i in &view.issues {
        let id = IssueId::parse(&i.id).unwrap();
        assert_eq!(*i, crate::view::issue_view(&w, &w.issues[&id]), "{id}");
    }
}
