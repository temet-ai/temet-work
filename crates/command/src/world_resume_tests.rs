//! Resuming the session of an agent whose program was lost: the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

pub(crate) use temet_work_world::fixture::world_resume::{HOUR, next_author, rota_events};
pub use temet_work_world::fixture::world_resume::{
    SESSION, agent, author, ended, lost, planned, resumed, rota12,
};

use crate::command::Commands as _;

use super::*;
use crate::ids::{MachineId, MilestoneId};
use crate::model::Stage;
use crate::settings::{Scope, Value};

#[test]
fn closed_discussions_preserve_the_original_workflow() {
    let id = rota12();
    for (name, role) in [("plan", Role::Refiner), ("repair", Role::Author)] {
        let [group, folder, mut sync, _] = rota_events();
        if let Event::IssueSynced { closed, .. } = &mut sync {
            *closed = true;
        }
        let mut log = vec![
            group,
            folder,
            Event::IssueFlowsEnabled,
            Event::Held,
            sync,
            crate::flow::tests::saved(
                &id,
                serde_json::json!([
                    {"name":"plan","model":"hex","effort":"high"},
                    {"name":"repair","checkout":"worktree","model":"hex","effort":"high"},
                    {"name":"review","reviewers":["vimes"]},{"name":"merge","merge":true}
                ]),
                1,
            ),
        ];

        log.extend([
            Event::SettingSet {
                scope: Scope::Task(id.clone()),
                role: Some(role),
                key: "machine".into(),
                value: Value::Text("pseudopolis".into()),
                by: "person".into(),
            },
            Event::Resumed,
        ]);
        let configure = |w: &mut World| {
            w.readers = Some("/srv/readers".into());
            w.daemon_host = Some("watch.invalid".into());
        };
        let mut w = World::replay(&log).0;
        configure(&mut w);
        let before = w.issues[&id].clone();
        let runs = w.runs_of(&id);
        let mut loaded = World::from_loaded(w.objects().without_done_plans(), Default::default());
        configure(&mut loaded);
        assert!(
            loaded
                .events(None, &crate::world::tests::named(&loaded, &id, name))
                .is_ok()
        );
        assert_eq!(before.stage, Stage::Done, "{name}");
        assert!(before.folder.is_none() && w.agents.is_empty());
        let command = crate::world::tests::named(&w, &id, name);
        let request = w.events(None, &command).unwrap().remove(0);
        let wire = serde_json::to_string(&request).unwrap();
        assert!(wire.contains("discussion") && !wire.contains("/srv"));
        let effects = w.apply(&request);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Discuss { request: 1, .. }]
        ));
        log.push(request);
        let l = w.launch_discussion(&id, 1).unwrap();
        assert_eq!(l.stage.as_deref(), Some(name));
        assert_eq!(l.brief.model.as_deref(), Some("hex"));
        assert_eq!(l.brief.effort.as_deref(), Some("high"));
        assert!(l.resume.is_none() && l.folder.is_none() && l.variant.is_none());
        assert_eq!(l.machine, MachineId::new("pseudopolis"));
        assert_eq!(l.brief.folder, w.readers_folder(&id.project, &l.machine));
        assert!(w.launch_refused(&l).is_none());
        let mut start = author(&l.agent.0, Some("hex"), Some(SESSION));
        if let Event::AgentStarted {
            role: r, folder, ..
        } = &mut start
        {
            *r = role;
            *folder = None;
        }
        log.extend([
            start,
            Event::AgentByPerson {
                agent: l.agent.clone(),
            },
            Event::LaunchPending {
                agent: l.agent.clone(),
            },
            Event::LaunchSettled {
                agent: l.agent.clone(),
                up: true,
            },
        ]);
        let mut replay = World::replay(&log).0;
        configure(&mut replay);
        let mut loaded =
            World::from_loaded(replay.objects().without_done_plans(), Default::default());
        configure(&mut loaded);
        for w in [&mut replay, &mut loaded] {
            let a = &w.agents[&l.agent];
            assert!(a.by_person && a.discussion == Some(1) && a.held.is_empty());
            assert_eq!(w.agent_folder(a), l.brief.folder);
            assert!(w.readers_folder_in_use(&id.project, &l.machine, None));
            assert!(!w.waiting_on(a) && !w.reminds(a) && !w.over_for_good(a));
            assert!(w.running(&id, role).is_none());
            assert!(w.missing().start.is_empty(), "{:?}", w.missing());
            assert_eq!(w.issues[&id].started_by, before.started_by);
            assert_eq!(w.issues[&id].flow, before.flow);
            assert_eq!(w.issues[&id].merged, before.merged);
            assert_eq!(w.issues[&id].stage, Stage::Done);
            assert_eq!(w.runs_of(&id), runs);
            assert_eq!(w.issues[&id].measured, before.measured);
            let command = crate::Command::Stop {
                agent: l.agent.clone(),
            };
            let stop = w.apply(&w.events(None, &command).unwrap()[0]);
            assert!(stop.contains(&Effect::StopAgent {
                agent: l.agent.clone()
            }));
            assert!(w.stopped_by(&id).is_none());
            w.apply(&ended(&l.agent.0));
            assert!(w.missing().start.is_empty());
            assert!(
                w.events(None, &crate::world::tests::named(w, &id, name))
                    .is_ok()
            );
        }
    }
}

#[test]
fn a_person_resumes_carrots_session_with_the_loops_launch() {
    let mut w = planned();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(rota12()),
        role: Some(Role::Author),
        key: "runtime".into(),
        value: Value::Text("alpha".into()),
        by: "person".into(),
    });
    w.apply_at(0, &author("carrot", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("carrot"));
    let mut expected = next_author(&w);
    expected.resume.as_mut().unwrap().by_person = true;
    expected.resume.as_mut().unwrap().message =
        crate::brief::resumed_by_person(Role::Author, &rota12(), &agent("carrot"));
    let mut prompt = crate::prompt::Prompt::default();
    prompt.push("resume", &expected.resume.as_ref().unwrap().message);
    expected.prompts.resume = Some(prompt);
    let launch = w.launch_resume(&agent("carrot")).expect("resume carrot");
    assert_eq!(launch, expected);
    let events = w
        .events(
            None,
            &crate::Command::ResumeAgent {
                at: None,
                agent: agent("carrot"),
            },
        )
        .unwrap();
    assert_eq!(
        events,
        vec![Event::AgentResumeAsked {
            at: None,
            agent: agent("carrot")
        }]
    );
    assert_eq!(
        w.apply(&events[0]),
        vec![Effect::ResumeAgent {
            at: None,
            agent: agent("carrot")
        }]
    );
    w.apply(&author(&launch.agent.0, None, Some(SESSION)));
    w.apply(&Event::AgentByPerson {
        agent: launch.agent.clone(),
    });
    w.apply(&resumed(&launch.agent.0, "carrot"));
    let a = &w.agents[&launch.agent];
    assert_eq!(a.resumed_from, Some(agent("carrot")));
    assert!(a.by_person);
    assert!(!w.over_for_good(a));
    assert!(!w.waiting_on(a));
    let closed = Event::IssueSynced {
        labels: None,
        issue: rota12(),
        title: "Mend the clock in the Watch House".into(),
        milestone: Some(MilestoneId::new("Hogswatch")),
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: true,
    };
    let effects = w.apply(&closed);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StopAgent { agent } if agent == &launch.agent))
    );
    let project = rota12().project;
    let resume = Effect::ResumeAgent {
        at: None,
        agent: agent("carrot"),
    };
    let stop = Effect::StopAgent {
        agent: launch.agent.clone(),
    };
    for (case, claims, allowed) in [
        (
            "project holder",
            crate::Claims {
                projects: [project.clone()].into(),
                ..Default::default()
            },
            true,
        ),
        ("other holder", crate::Claims::default(), false),
        (
            "paused",
            crate::Claims {
                projects: [project.clone()].into(),
                paused: Some("renewal lost".into()),
                ..Default::default()
            },
            false,
        ),
        (
            "competing issue claim",
            crate::Claims {
                projects: [project].into(),
                others: [(crate::Stream::Issue(rota12()), "lancre".into())].into(),
                ..Default::default()
            },
            false,
        ),
    ] {
        w.claims = Some(claims);
        assert_eq!(w.acts_on(&resume), allowed, "{case}: resume");
        assert_eq!(w.acts_on(&stop), allowed, "{case}: stop");
        assert_eq!(w.looks_after(&launch.agent), allowed, "{case}: supervision");
    }
    w.claims = None;
    let effects = w.apply(&Event::AgentStoppedByPerson {
        agent: launch.agent.clone(),
    });
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::StopAgent { agent } if agent == &launch.agent))
    );
}

#[test]
fn manual_resume_refuses_each_unavailable_session_with_a_reason() {
    for (case, expected) in [
        ("live", "still live"),
        ("runtime", "resumes no session"),
        ("stopped", "a person stopped"),
        ("machine", "cannot place"),
        ("session", "session id is unknown"),
        ("agent", "person's command"),
        ("held", "daemon is held"),
        ("later", "ran later"),
        ("unassigned", "took carrot off"),
        ("moved", "moved"),
    ] {
        let mut w = planned();
        w.apply(&author("carrot", None, Some(SESSION)));
        if case != "live" {
            w.apply(&ended("carrot"));
        }
        match case {
            "runtime" => {
                w.catalog.insert(
                    "runtime".into(),
                    crate::settings::Choice {
                        key: "runtime".into(),
                        allowed: vec!["alpha".into()],
                        default: Some("alpha".into()),
                        takes: Default::default(),
                        accounts: vec![],
                        resumes: vec![],
                    },
                );
            }
            "stopped" => {
                w.apply(&Event::AgentStoppedByPerson {
                    agent: agent("carrot"),
                });
            }
            "machine" => {
                w.agents.get_mut(&agent("carrot")).unwrap().machine = MachineId::new("lancre");
            }
            "held" => {
                w.held = true;
            }
            "later" => {
                w.apply(&author("vimes", None, Some(SESSION)));
                w.apply(&ended("vimes"));
            }
            "unassigned" => {
                w.agents.get_mut(&agent("carrot")).unwrap().unassigned = true;
            }
            "moved" => {
                w.apply(&Event::Moved {
                    issue: rota12(),
                    stage: Stage::New,
                });
            }
            "session" => {
                w.agents.get_mut(&agent("carrot")).unwrap().session_id = None;
            }
            _ => {}
        }
        let by = (case == "agent").then(|| agent("carrot"));
        let why = w
            .events(
                by.as_ref(),
                &crate::Command::ResumeAgent {
                    at: None,
                    agent: agent("carrot"),
                },
            )
            .expect_err(case);
        assert!(why.contains(expected), "{case}: {why}");
    }
}
