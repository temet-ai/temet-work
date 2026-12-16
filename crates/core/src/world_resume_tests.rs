//! Resuming the session of an agent whose program was lost: the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

use crate::command::Commands as _;

use super::*;
use crate::ids::{FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::model::{Plan, Stage};
use crate::settings::{Scope, Value};

const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// One hour, in milliseconds.
const HOUR: u64 = 60 * 60 * 1000;

/// One minute, in milliseconds.
const MINUTE: u64 = 60 * 1000;

fn rota12() -> IssueId {
    IssueId::new("ankh-morpork/watch", "12")
}

fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

/// A world where ankh-morpork/watch#12 has a plan and a work folder, `w1` on the machine
/// `pseudopolis`, so its author starts there.
fn planned() -> World {
    World::replay(&rota_events()).0
}

fn rota_events() -> [Event; 4] {
    [
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh-morpork/watch")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Hogswatch")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("ankh-morpork/watch"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/rota/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: rota12(),
            plan: Plan::default(),
        },
    ]
}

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

/// The start of `id`, an author of ankh-morpork/watch#12 in `w1`, with `model` and the
/// session `session`.
fn author(id: &str, model: Option<&str>, session: Option<&str>) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(rota12()),
        machine: MachineId::new("pseudopolis"),
        folder: Some(FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: model.map(String::from),
        session_id: session.map(String::from),
    }
}

fn lost(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: true,
    }
}

fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: false,
    }
}

fn resumed(id: &str, from: &str) -> Event {
    Event::SessionResumed {
        agent: agent(id),
        from: agent(from),
        session_id: SESSION.into(),
    }
}

/// The launch of the next author of ankh-morpork/watch#12, in `w1`.
fn next_author(w: &World) -> crate::launch::Launch {
    assert_eq!(
        w.missing().start,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: rota12(),
            folder: Some(FolderId::new("w1")),
        }]
    );
    w.launch(
        &GroupId::new("watch"),
        Role::Author,
        &rota12(),
        Some(&FolderId::new("w1")),
    )
    .expect("a launch")
}

/// A world where author-1, with the session [`SESSION`], was lost an hour into
/// its work on ankh-morpork/watch#12.
fn lost_an_hour_in() -> World {
    let mut w = planned();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    w
}

#[test]
fn a_lost_author_is_resumed_from_the_last_session_that_ran_and_hears_its_fixes_first() {
    a_lost_author_with_a_session_id_is_resumed();
    a_resumed_author_lost_after_five_minutes_is_resumed_again();
    a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume();
    an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt();
}

#[test]
fn an_author_starts_fresh_when_its_lost_session_cannot_be_carried_on() {
    type Case = (&'static str, fn() -> World);
    let cases: [Case; 7] = [
        ("a lost author with no session id", || {
            let mut w = planned();
            w.apply(&author("author-1", None, None));
            w.apply(&lost("author-1"));
            w
        }),
        ("an author that ended by itself", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&ended("author-1"));
            w
        }),
        (
            "an author whose model changed since: the model chosen now is not the one it ran",
            || {
                let mut w = planned();
                w.apply(&author("author-1", Some("haiku"), Some(SESSION)));
                w.apply(&lost("author-1"));
                w
            },
        ),
        ("an agent moved by a person and never briefed", || {
            let mut w = lost_an_hour_in();
            let a = w.agents.get_mut(&agent("author-1")).expect("author-1");
            a.moved_from = Some(IssueId::new("ankh-morpork/watch", "9"));
            a.briefed = false;
            w
        }),
        ("a resumed author lost within five minutes", || {
            let mut w = lost_an_hour_in();
            w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
            w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
            w.apply_at(HOUR + 3 * MINUTE, &lost("author-2"));
            w
        }),
        ("a resume with no times known", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&lost("author-1"));
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&lost("author-2"));
            w
        }),
        ("a resume that never ran", || {
            let mut w = lost_an_hour_in();
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&Event::AgentNotStarted {
                agent: agent("author-2"),
                why: format!("the resume of session {SESSION} ended at once; a fresh one starts"),
            });
            w
        }),
    ];
    use crate::launch::Fresh;
    let reasons = [
        Fresh::NoSession,
        Fresh::NotWaitedOn,
        Fresh::ModelChanged,
        Fresh::MovedUnbriefed,
        Fresh::LostSoonAfterResume,
        Fresh::UnknownDuration,
        Fresh::NotStarted,
    ];
    for ((case, world), why) in cases.into_iter().zip(reasons) {
        let launch = next_author(&world());
        assert_eq!(launch.resume, None, "{case}");
        assert_eq!(launch.fresh, Some(why), "{case}");
    }
}

#[test]
fn resumed_authors_count_toward_the_lost_limit_and_a_resume_survives_a_replay() {
    resumed_authors_count_toward_the_lost_limit();
    a_resume_and_a_found_session_id_survive_a_replay();
}

#[test]
fn a_resumed_session_stays_on_the_lost_agents_account_or_the_daemons_own_sign_in() {
    a_resumed_session_keeps_the_lost_agents_account();
    a_resumed_session_on_the_daemons_own_sign_in_stays_on_it();
}

fn a_lost_author_with_a_session_id_is_resumed() {
    let w = lost_an_hour_in();
    let launch = next_author(&w);
    assert_eq!(launch.agent, agent("author-2"));
    assert_eq!(launch.machine, MachineId::new("pseudopolis"));
    let resume = launch.resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
    assert_eq!(resume.session_id, SESSION);
    assert!(
        resume.message.contains("author of ankh-morpork/watch#12")
            && resume.message.contains("author-1"),
        "{}",
        resume.message
    );
    assert!(
        launch.brief.task.contains("Mend the clock"),
        "the brief stays whole for a fresh start"
    );
}

fn an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt() {
    let mut w = lost_an_hour_in();
    let i = w.issues.get_mut(&rota12()).expect("ankh-morpork/watch#12");
    i.stage = Stage::Fixing { round: 1 };
    i.told = false;
    i.fix = vec!["The clock strikes thirteen".into()];
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("Fix these") && resume.message.contains("strikes thirteen"),
        "its session has not heard the fixes, so its first prompt is them: {}",
        resume.message
    );
    w.issues
        .get_mut(&rota12())
        .expect("ankh-morpork/watch#12")
        .told = true;
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("program was lost"),
        "it had heard them: {}",
        resume.message
    );
}

fn a_resumed_author_lost_after_five_minutes_is_resumed_again() {
    let mut w = lost_an_hour_in();
    w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
    w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
    w.apply_at(HOUR + 7 * MINUTE, &lost("author-2"));
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-2"));
    assert_eq!(resume.session_id, SESSION, "the same session, carried on");
}

fn a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume() {
    let mut w = lost_an_hour_in();
    w.apply(&author("author-2", None, Some("f-2")));
    w.apply(&Event::AgentNotStarted {
        agent: agent("author-2"),
        why: "the runner could not be reached".into(),
    });
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
}

fn resumed_authors_count_toward_the_lost_limit() {
    let mut w = planned();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(rota12()),
        role: Some(Role::Author),
        key: "starts".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    for n in 2_u64..=3 {
        let id = format!("author-{n}");
        let from = format!("author-{}", n - 1);
        assert!(next_author(&w).resume.is_some(), "{id} resumes");
        let at = n * HOUR;
        w.apply_at(at, &author(&id, None, Some("fresh")));
        w.apply_at(at, &resumed(&id, &from));
        w.apply_at(at + HOUR, &lost(&id));
    }
    let missing = w.missing();
    assert_eq!(missing.start, vec![]);
    assert_eq!(
        missing.given_up,
        [
            "ankh-morpork/watch#12: the programs of 3 authors were lost before it moved on; no more are started"
        ]
    );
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

/// A lost author's session is in the folder of the account it started under,
/// so the author that carries it on starts under that account, not the first
/// listed one.
fn a_resumed_session_keeps_the_lost_agents_account() {
    use crate::model::AgentAccount;
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    let home = AgentAccount {
        name: "home".into(),
        folder: "/home/vimes/.alpha-home".into(),
    };
    w.apply_at(
        0,
        &Event::AgentAccount {
            agent: agent("author-1"),
            account: home.clone(),
        },
    );
    w.apply_at(HOUR, &lost("author-1"));
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &rota12(),
            Some(&FolderId::new("w1")),
        )
        .expect("a launch");
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, Some(home));
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", Some("home")))
    );
}

/// A lost agent that ran on the daemon's own sign-in carries on there, not
/// under the listed accounts.
fn a_resumed_session_on_the_daemons_own_sign_in_stays_on_it() {
    let mut w = with_two_accounts();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    let launch = next_author(&w);
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, None, "on the daemon's own sign-in");
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", None))
    );
}

fn next_start() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: rota12(),
        folder: Some(FolderId::new("w1")),
    }
}

fn account(runtime: &str, name: Option<&str>) -> crate::model::Account {
    crate::model::Account {
        runtime: runtime.into(),
        machine: MachineId::new("pseudopolis"),
        name: name.map(String::from),
    }
}

/// [`planned`], with accounts `work` and `home` of runtime alpha listed in
/// that order.
fn with_two_accounts() -> World {
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w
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
